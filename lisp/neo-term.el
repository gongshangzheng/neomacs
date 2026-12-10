;;; neo-term.el --- GPU-accelerated terminal emulator for Neomacs -*- lexical-binding: t -*-

;; Copyright (C) 2026 Neomacs Contributors
;; License: GPL-3.0-or-later

;;; Commentary:

;; neo-term provides a GPU-accelerated terminal emulator backed by
;; rio-vt + portable-pty + wgpu, integrated into the neomacs display engine.
;;
;; Three display modes:
;;   - Window mode: terminal fills a regular Emacs window/buffer
;;   - Inline mode: terminal embedded inline in a buffer (like images)
;;   - Floating mode: terminal rendered as a floating overlay
;;
;; Usage:
;;   M-x neo-term          -- open a terminal in the current window
;;   M-x neo-term-floating -- open a floating terminal overlay

;;; Code:

(require 'cl-lib)
(require 'color)

(defgroup neo-term nil
  "GPU-accelerated terminal emulator."
  :group 'terminals
  :prefix "neo-term-")

(defcustom neo-term-shell nil
  "Shell program to run.  nil means use `explicit-shell-file-name' or $SHELL."
  :type '(choice (const :tag "Default" nil) string)
  :group 'neo-term)

(defcustom neo-term-default-cols 80
  "Default terminal width in columns."
  :type 'integer
  :group 'neo-term)

(defcustom neo-term-default-rows 24
  "Default terminal height in rows."
  :type 'integer
  :group 'neo-term)

(defcustom neo-term-palette nil
  "The 16 ANSI colors neo-term draws, or nil to derive them from the theme.
Each entry is a \"#RRGGBB\" string, in the standard ANSI order: black,
red, green, yellow, blue, magenta, cyan, white, then the same eight in
their bright variants.

When nil, neo-term prefers the theme's `ansi-color-*' faces.  This build
defines none of them, so what actually happens is that the built-in xterm
colors are desaturated and re-lit to match the frame (see
`neo-term--theme-fitted-palette'), which is what keeps a terminal from
shouting pure red and magenta inside a muted theme."
  :type '(choice (const :tag "Follow theme" nil)
                 (repeat :tag "Palette" string)))
(defcustom neo-term-symbol-font nil
  "Font family used for symbol (Private Use Area) cells.
These are the code points icon fonts such as Nerd Fonts put glyphs in.
When nil, the first family in `font-family-list' whose name contains
\"Nerd Font\" is used; failing that the frame font is used unchanged,
and a Private Use Area code point resolves through the frame font's
fallback chain instead."
  :type '(choice (const :tag "Detect Nerd Font" nil) string)
  :group 'neo-term)

(defvar neo-term--terminals (make-hash-table :test 'eql)
  "Hash table mapping terminal-id to terminal info plists.")

(defvar neo-term--next-buffer-num 1
  "Next buffer number for naming.")

;; These are Rust builtins routed through the active GUI display host.
(declare-function neomacs-terminal-create "neovm-core"
                  (cols rows mode &optional shell))
(declare-function neomacs-terminal-write "neovm-core"
                  (terminal-id string))
(declare-function neomacs-terminal-resize "neovm-core"
                  (terminal-id cols rows))
(declare-function neomacs-terminal-destroy "neovm-core"
                  (terminal-id))
(declare-function neomacs-terminal-set-float "neovm-core"
                  (terminal-id x y opacity))
(declare-function neomacs-terminal-set-palette "neovm-core"
                  (terminal-id colors))
(declare-function neomacs-terminal-set-symbol-font "neovm-core"
                  (terminal-id family))
(declare-function neomacs-terminal-get-text "neovm-core"
                  (terminal-id))

(defun neo-term--shell-path ()
  "Return shell program to use."
  (or neo-term-shell
      (bound-and-true-p explicit-shell-file-name)
      (getenv "SHELL")
      "/bin/sh"))

(defconst neo-term--builtin-palette
  '("#000000" "#cd0000" "#00cd00" "#cdcd00" "#0000ee" "#cd00cd" "#00cdcd" "#e5e5e5"
    "#7f7f7f" "#ff0000" "#00ff00" "#ffff00" "#5c5cff" "#ff00ff" "#00ffff" "#ffffff")
  "neo-term's built-in xterm 16-color palette.
Mirrors `DEFAULT_PALETTE' in neomacs-display-runtime's terminal/colors.rs.")

(defconst neo-term--ansi-faces
  '(ansi-color-black ansi-color-red ansi-color-green ansi-color-yellow
    ansi-color-blue ansi-color-magenta ansi-color-cyan ansi-color-white
    ansi-color-bright-black ansi-color-bright-red ansi-color-bright-green
    ansi-color-bright-yellow ansi-color-bright-blue ansi-color-bright-magenta
    ansi-color-bright-cyan ansi-color-bright-white)
  "ANSI color faces, in palette order.

These are NOT guaranteed to exist: neomacs currently defines no
`ansi-color-*' face at all, and `face-attribute' signals `Invalid face'
for an undefined face.  Always probe with `facep' first.")

(defconst neo-term--saturation-scale 0.62
  "How much of the built-in palette's saturation the derived palette keeps.")

(defconst neo-term--dark-lightness '(0.60 . 0.80)
  "Lightness range for ANSI colors on a dark frame.")

(defconst neo-term--light-lightness '(0.28 . 0.46)
  "Lightness range for ANSI colors on a light frame.")

(defconst neo-term--bright-lightness-bump 0.06
  "Lightness added to the bright eight after clamping.")

(defun neo-term--rgb-to-hex (rgb)
  "Return RGB, a list of 0.0-1.0 components, as \"#rrggbb\"."
  (apply #'format "#%02x%02x%02x"
         (mapcar (lambda (component)
                   (max 0 (min 255 (round (* 255.0 component)))))
                 rgb)))

(defun neo-term--hex-color (color)
  "Return COLOR as \"#rrggbb\", or nil when it does not name a color."
  (let ((rgb (ignore-errors (color-name-to-rgb color))))
    (when (and (consp rgb) (numberp (car rgb)))
      (neo-term--rgb-to-hex rgb))))

(defun neo-term--face-attribute-color (face attribute)
  "Return FACE's ATTRIBUTE as \"#rrggbb\", or nil when it is not a color."
  (when (facep face)
    (neo-term--hex-color (ignore-errors (face-attribute face attribute nil t)))))

(defun neo-term--luma (hex)
  "Relative brightness of HEX."
  (pcase-let ((`(,red ,green ,blue) (color-name-to-rgb hex)))
    (+ (* 0.2126 red) (* 0.7152 green) (* 0.0722 blue))))

(defun neo-term--mix (from to weight)
  "Return FROM blended toward TO by WEIGHT, as \"#rrggbb\"."
  (neo-term--rgb-to-hex
   (cl-mapcar (lambda (a b) (+ (* a (- 1.0 weight)) (* b weight)))
              (color-name-to-rgb from) (color-name-to-rgb to))))

(defun neo-term--distinct-palette (colors toward)
  "Return COLORS with duplicates nudged toward TOWARD, in palette order.
Themes are free to make `line-number' and `shadow' the same color (neomacs
does), which would leave ANSI black and bright black indistinguishable."
  (let ((seen nil) (result nil))
    (dolist (color colors)
      (let ((candidate color) (steps 1))
        (while (and (member candidate seen) (< steps 17))
          (setq candidate (neo-term--mix color toward (min 1.0 (* 0.08 steps))))
          (cl-incf steps))
        (push candidate seen)
        (push candidate result)))
    (nreverse result)))

(defun neo-term--fit-color (hex range bump)
  "Desaturate HEX, move its lightness into RANGE, then add BUMP."
  (pcase-let* ((`(,hue ,saturation ,lightness)
                (apply #'color-rgb-to-hsl (color-name-to-rgb hex)))
               (saturation (* neo-term--saturation-scale saturation))
               (lightness (min (cdr range) (max (car range) lightness))))
    (neo-term--rgb-to-hex
     (apply #'color-hsl-to-rgb
            (list hue saturation (min 1.0 (+ lightness bump)))))))

(defun neo-term--ansi-face-palette ()
  "Return the theme's `ansi-color-*' faces as 16 colors, or nil.
Nil means at least one slot is undefined or unspecified — a partial mix of
two palettes would be worse than one consistent palette."
  (let ((colors (mapcar (lambda (face)
                          (neo-term--face-attribute-color face :foreground))
                        neo-term--ansi-faces)))
    (and (cl-every #'identity colors) colors)))

(defun neo-term--theme-fitted-palette ()
  "The built-in palette desaturated and fitted to this frame's brightness.
nil when the frame's own colors cannot be resolved (e.g. batch), so a
caller can fall back to the untouched built-in palette."
  (ignore-errors
    (let ((bg (neo-term--face-attribute-color 'default :background))
          (fg (neo-term--face-attribute-color 'default :foreground)))
      (when (and bg fg)
        (let* ((range (if (< (neo-term--luma bg) (neo-term--luma fg))
                          neo-term--dark-lightness
                        neo-term--light-lightness))
               ;; Slot 0/7/8 are "surface" colors, not hues: take the theme's
               ;; own dim foreground, text foreground and shadow so the
               ;; terminal's black/white/bright-black agree with the frame.
               (special `((0 . ,(or (neo-term--face-attribute-color
                                     'line-number :foreground)
                                    (neo-term--mix bg fg 0.45)))
                          (7 . ,fg)
                          (8 . ,(or (neo-term--face-attribute-color
                                     'shadow :foreground)
                                    (neo-term--mix bg fg 0.55))))))
          (neo-term--distinct-palette
           (cl-loop for hex in neo-term--builtin-palette
                    for index from 0
                    collect (or (cdr (assq index special))
                                (neo-term--fit-color
                                 hex range
                                 (if (>= index 8)
                                     neo-term--bright-lightness-bump
                                   0.0))))
           fg))))))

(defun neo-term--palette ()
  "Return the 16 colors neo-term should draw.
Order of precedence: the user's `neo-term-palette', the theme's own
`ansi-color-*' faces when this build defines them, the desaturated
theme-fitted built-in palette, and finally the raw built-in palette."
  (or neo-term-palette
      (neo-term--ansi-face-palette)
      (neo-term--theme-fitted-palette)
      neo-term--builtin-palette))

(defun neo-term--apply-palette (terminal-id)
  "Give TERMINAL-ID its ANSI colors."
  (condition-case err
      (neomacs-terminal-set-palette terminal-id (neo-term--palette))
    (error
     (message "neo-term: could not set palette: %s" (error-message-string err)))))

(defvar neo-term--symbol-font-cache :neo-term-unset
  "Cached auto-detected symbol font family; `:neo-term-unset' means not yet computed.
`font-family-list' costs ~90 ms per call in the GUI (it re-enumerates the
system fonts), and this detection runs on every terminal creation, so the
result is computed once per session.  Trade-off: installing a Nerd Font
mid-session is noticed only after resetting this variable or restarting.
The user-facing `neo-term-symbol-font' is read fresh on every call and is
never cached.")

(defun neo-term--symbol-font ()
  "Return the family for symbol cells, or nil.
Private Use Area code points (where Nerd Font icons live) have no glyph in
the frame font, and its fallback chain reaches a CJK font that maps the
same code points to unrelated CJK glyphs.  Naming the icon family keeps
those cells on the font that actually has the icons."
  (or neo-term-symbol-font
      (if (eq neo-term--symbol-font-cache :neo-term-unset)
          (setq neo-term--symbol-font-cache
                (cl-find-if (lambda (family)
                              (string-match-p "Nerd Font\\|NF\\'" family))
                            (font-family-list)))
        neo-term--symbol-font-cache)))

(defun neo-term--create (cols rows mode &optional shell)
  "Create a terminal.  MODE is 0=Window, 1=Inline, 2=Floating.
Returns terminal ID or nil on failure."
  (let ((shell-path (or shell (neo-term--shell-path))))
    (condition-case err
        (let ((id (neomacs-terminal-create cols rows mode shell-path)))
          (when (and id (> id 0))
            (ignore-errors (neomacs-terminal-set-symbol-font id (neo-term--symbol-font)))
            (puthash id (list :id id :cols cols :rows rows :mode mode
                              :shell shell-path)
                     neo-term--terminals)
            (neo-term--apply-palette id)
            id))
      (error
       (message "neo-term: failed to create terminal: %s" (error-message-string err))
       nil))))

(defun neo-term--destroy (terminal-id)
  "Destroy a terminal."
  (when terminal-id
    (ignore-errors (neomacs-terminal-destroy terminal-id))
    (remhash terminal-id neo-term--terminals)))

(defun neo-term--write (terminal-id string)
  "Send STRING to the terminal."
  (when (and terminal-id string)
    (neomacs-terminal-write terminal-id string)))

(defun neo-term--resize (terminal-id cols rows)
  "Resize a terminal."
  (when terminal-id
    (neomacs-terminal-resize terminal-id cols rows)))

;;; Major mode

(defvar neo-term-mode-map
  (let ((map (make-sparse-keymap)))
    ;; Suppress default self-insert so stray keys don't modify the buffer
    (suppress-keymap map t)

    ;; All printable ASCII characters (space=32 through ~=126)
    (dotimes (i 95)
      (define-key map (string (+ i 32)) #'neo-term-send-key))

    ;; Standard editing keys
    (define-key map (kbd "RET") #'neo-term-send-return)
    (define-key map (kbd "DEL") #'neo-term-send-backspace)
    (define-key map (kbd "<backspace>") #'neo-term-send-backspace)
    (define-key map (kbd "TAB") #'neo-term-send-tab)
    (define-key map [escape] #'neo-term-send-escape)

    ;; Arrow keys, navigation keys, and function keys (send ANSI sequences)
    (dolist (key '("<up>" "<down>" "<left>" "<right>"
                   "<home>" "<end>" "<prior>" "<next>"
                   "<insert>" "<delete>"
                   "<f1>" "<f2>" "<f3>" "<f4>" "<f5>" "<f6>"
                   "<f7>" "<f8>" "<f9>" "<f10>" "<f11>" "<f12>"))
      (define-key map (kbd key) #'neo-term-send-special))

    ;; Control keys sent directly to terminal (C-a=1 .. C-z=26)
    ;; Skip C-c(3)=our prefix, C-i(9)=TAB, C-m(13)=RET
    (dotimes (i 26)
      (let ((ctrl-char (1+ i)))
        (unless (memq ctrl-char '(3 9 13))
          (define-key map (vector ctrl-char) #'neo-term-send-ctrl))))

    ;; C-c prefix for Emacs-level commands
    (define-key map (kbd "C-c C-c") #'neo-term-send-ctrl-c)
    (define-key map (kbd "C-c C-d") #'neo-term-send-ctrl-d)
    (define-key map (kbd "C-c C-z") #'neo-term-send-ctrl-z)
    (define-key map (kbd "C-c C-\\") #'neo-term-send-ctrl-backslash)
    (define-key map (kbd "C-c C-q") #'neo-term-quit)
    map)
  "Keymap for `neo-term-mode'.")

(define-derived-mode neo-term-mode fundamental-mode "NeoTerm"
  "Major mode for neo-term GPU terminal buffers.

\\{neo-term-mode-map}"
  :group 'neo-term
  (setq-local buffer-read-only t)
  (setq-local truncate-lines t)
  (setq-local neo-term--id nil)
  (add-hook 'kill-buffer-hook #'neo-term--kill-buffer-terminal nil t))

(defvar-local neo-term--id nil
  "Terminal ID for this buffer.")

(defun neo-term--kill-buffer-terminal ()
  "Destroy the terminal owned by the buffer being killed."
  (when neo-term--id
    (let ((id neo-term--id))
      ;; Clear first so errors or recursive buffer cleanup cannot queue a
      ;; second destroy for the same host-owned terminal.
      (setq neo-term--id nil)
      (neo-term--destroy id))))

(defun neo-term-send-key ()
  "Send the current key to the terminal."
  (interactive)
  (when neo-term--id
    (let* ((keys (this-command-keys))
           (str (if (stringp keys) keys (string (event-basic-type last-input-event)))))
      (neo-term--write neo-term--id str))))

(defun neo-term-send-return ()
  "Send Return to the terminal."
  (interactive)
  (when neo-term--id (neo-term--write neo-term--id "\r")))

(defun neo-term-send-backspace ()
  "Send Backspace to the terminal."
  (interactive)
  (when neo-term--id (neo-term--write neo-term--id "\177")))

(defun neo-term-send-tab ()
  "Send Tab to the terminal."
  (interactive)
  (when neo-term--id (neo-term--write neo-term--id "\t")))

(defun neo-term-send-escape ()
  "Send Escape to the terminal."
  (interactive)
  (when neo-term--id (neo-term--write neo-term--id "\e")))

(defun neo-term-send-ctrl ()
  "Send control character to the terminal."
  (interactive)
  (when neo-term--id
    (neo-term--write neo-term--id (string last-input-event))))

(defun neo-term-send-special ()
  "Send special key (arrows, function keys, etc.) as ANSI escape sequence."
  (interactive)
  (when neo-term--id
    (let ((seq (neo-term--key-to-ansi last-input-event)))
      (when seq (neo-term--write neo-term--id seq)))))

(defun neo-term--key-to-ansi (key)
  "Convert Emacs KEY event symbol to ANSI escape sequence string."
  (pcase key
    ('up     "\e[A")
    ('down   "\e[B")
    ('right  "\e[C")
    ('left   "\e[D")
    ('home   "\e[H")
    ('end    "\e[F")
    ('prior  "\e[5~")
    ('next   "\e[6~")
    ('insert "\e[2~")
    ('delete "\e[3~")
    ('f1  "\eOP")
    ('f2  "\eOQ")
    ('f3  "\eOR")
    ('f4  "\eOS")
    ('f5  "\e[15~")
    ('f6  "\e[17~")
    ('f7  "\e[18~")
    ('f8  "\e[19~")
    ('f9  "\e[20~")
    ('f10 "\e[21~")
    ('f11 "\e[23~")
    ('f12 "\e[24~")))

(defun neo-term-send-ctrl-c ()
  "Send C-c to the terminal."
  (interactive)
  (when neo-term--id (neo-term--write neo-term--id "\003")))

(defun neo-term-send-ctrl-d ()
  "Send C-d to the terminal."
  (interactive)
  (when neo-term--id (neo-term--write neo-term--id "\004")))

(defun neo-term-send-ctrl-z ()
  "Send C-z to the terminal."
  (interactive)
  (when neo-term--id (neo-term--write neo-term--id "\032")))

(defun neo-term-send-ctrl-backslash ()
  "Send C-\\ to the terminal."
  (interactive)
  (when neo-term--id (neo-term--write neo-term--id "\034")))

(defun neo-term-quit ()
  "Kill the terminal and close the buffer."
  (interactive)
  (kill-buffer))

(defun neo-term--handle-exit (terminal-id)
  "Handle terminal TERMINAL-ID process exit."
  (dolist (buf (buffer-list))
    (with-current-buffer buf
      (when (and (eq major-mode 'neo-term-mode)
                 (eql neo-term--id terminal-id))
        (neo-term--destroy terminal-id)
        (setq neo-term--id nil)
        (let ((inhibit-read-only t))
          (goto-char (point-max))
          (insert "\n[Process exited]\n"))
        (message "neo-term: terminal %d exited" terminal-id)))))

(defun neo-term--handle-create-failed (terminal-id error)
  "Handle creation failure ERROR for TERMINAL-ID."
  ;; Retire the failed reservation through the typed Rust lifecycle.  There is
  ;; no PTY to tear down, but the renderer must acknowledge removal of the ID.
  (ignore-errors (neomacs-terminal-destroy terminal-id))
  (remhash terminal-id neo-term--terminals)
  (dolist (buf (buffer-list))
    (with-current-buffer buf
      (when (and (eq major-mode 'neo-term-mode)
                 (eql neo-term--id terminal-id))
        ;; The renderer owns the failed lifecycle record; clearing the local
        ;; ID prevents kill-buffer cleanup from attempting to destroy it.
        (setq neo-term--id nil)
        (let ((inhibit-read-only t))
          (goto-char (point-max))
          (insert (format "\n[Terminal creation failed: %s]\n" error)))
        (message "neo-term: terminal %d creation failed: %s"
                 terminal-id error)))))

(defun neo-term--handle-title-changed (terminal-id title)
  "Handle terminal TERMINAL-ID title change to TITLE."
  (dolist (buf (buffer-list))
    (with-current-buffer buf
      (when (and (eq major-mode 'neo-term-mode)
                 (eql neo-term--id terminal-id))
        (rename-buffer (format "*neo-term: %s*" title) t)))))

(defvar neo-term-exit-functions nil
  "Functions called with a terminal ID after its child process exits.")

(defvar neo-term-create-failed-functions nil
  "Functions called with a terminal ID and renderer creation error.")

(defvar neo-term-title-changed-functions nil
  "Functions called with a terminal ID and its new title.")

(add-hook 'neo-term-exit-functions #'neo-term--handle-exit)
(add-hook 'neo-term-create-failed-functions #'neo-term--handle-create-failed)
(add-hook 'neo-term-title-changed-functions #'neo-term--handle-title-changed)

;;; Public API

;;;###autoload
(defun neo-term ()
  "Open a new GPU-accelerated terminal in the current window."
  (interactive)
  (let* ((buf-name (format "*neo-term-%d*" neo-term--next-buffer-num))
         (buf (get-buffer-create buf-name)))
    (switch-to-buffer buf)
    (neo-term-mode)
    ;; The Rust boundary captures the current buffer as the typed owner of a
    ;; Window terminal, so creation must occur after switching to BUF.
    (let ((id (neo-term--create neo-term-default-cols neo-term-default-rows
                                0))) ; mode=0 (Window)
      (unless id
        (kill-buffer buf)
        (error "Failed to create terminal"))
      (cl-incf neo-term--next-buffer-num)
      (setq-local neo-term--id id)
      (message "neo-term: terminal %d created (%dx%d)"
               id neo-term-default-cols neo-term-default-rows))))

;;;###autoload
(defun neo-term-floating (&optional x y cols rows)
  "Open a floating GPU terminal overlay.
Optional X, Y set the floating position.
Optional COLS, ROWS set the terminal size."
  (interactive)
  (let* ((cols (or cols neo-term-default-cols))
         (rows (or rows neo-term-default-rows))
         (id (neo-term--create cols rows 2))) ; mode=2 (Floating)
    (unless id
      (error "Failed to create floating terminal"))
    (when (or x y)
      (neomacs-terminal-set-float
       id (or x 100.0) (or y 100.0) 0.95))
    (message "neo-term: floating terminal %d created (%dx%d)" id cols rows)
    id))

(provide 'neo-term)
;;; neo-term.el ends here
