;;; org-open-probe.el --- Isolated GUI latency probe for one Org file -*- lexical-binding: t; -*-

;; Usage:
;;   ORG_PROBE_FILE=/tmp/copy.org ORG_PROBE_OUT=/tmp/probe.tsv \
;;     neomacs --init-directory /tmp/empty-init.d -l tools/bench/org-open-probe.el
;;
;; The probe never saves the input. It disables backups, auto-save, and lock
;; files, measures a real GUI frame, and writes one TSV row per phase. Set
;; ORG_PROBE_WARMUP=1 to load Org and resolve the base fonts before measuring,
;; which separates steady-state file opening from first-use library loading.
;;
;; Environment:
;;   ORG_PROBE_FILE      file to open (required)
;;   ORG_PROBE_OUT       TSV output path (required)
;;   ORG_PROBE_WARMUP    "1" loads Org and warms one small Org buffer first
;;   ORG_PROBE_WIDTH     frame columns (default 160)
;;   ORG_PROBE_HEIGHT    frame lines (default 48)
;;   ORG_PROBE_TYPING    keystrokes to measure (default 12; 0 disables)
;;   ORG_PROBE_TIMEOUT   seconds before the probe exits with status 124

(require 'cl-lib)

(defvar org-probe/file (getenv "ORG_PROBE_FILE"))
(defvar org-probe/out (getenv "ORG_PROBE_OUT"))
(defvar org-probe/warmup (equal (getenv "ORG_PROBE_WARMUP") "1"))
(defvar org-probe/width (string-to-number (or (getenv "ORG_PROBE_WIDTH") "160")))
(defvar org-probe/height (string-to-number (or (getenv "ORG_PROBE_HEIGHT") "48")))
(defvar org-probe/typing (string-to-number (or (getenv "ORG_PROBE_TYPING") "12")))
(defvar org-probe/timeout (string-to-number (or (getenv "ORG_PROBE_TIMEOUT") "300")))

(unless (and org-probe/file org-probe/out)
  (error "ORG_PROBE_FILE and ORG_PROBE_OUT are required"))

(setq create-lockfiles nil
      make-backup-files nil
      auto-save-default nil
      inhibit-startup-screen t
      initial-scratch-message nil
      use-dialog-box nil)

(run-with-timer org-probe/timeout nil (lambda () (kill-emacs 124)))

(defun org-probe/emit (line)
  (with-temp-buffer
    (insert line)
    (append-to-file (point-min) (point-max) org-probe/out)))

(defun org-probe/row (phase start)
  (let ((wall (- (float-time) start)))
    (org-probe/emit (format "%s\t%.6f\t%d\t%.6f\n"
                            phase wall gcs-done gc-elapsed))
    wall))

(defun org-probe/measure (phase function)
  (let ((start (float-time)))
    (funcall function)
    (org-probe/row phase start)))

(defun org-probe/redisplay ()
  (redisplay t))

(defun org-probe/kill-test-buffer ()
  (let ((buffer (get-file-buffer org-probe/file)))
    (when (buffer-live-p buffer)
      (with-current-buffer buffer
        (set-buffer-modified-p nil))
      (kill-buffer buffer))))

(defun org-probe/warmup ()
  (require 'org)
  (let ((file (make-temp-file "org-probe-warmup" nil ".org")))
    (with-temp-file file
      (insert "* warmup\nhello world\n"))
    (unwind-protect
        (progn
          (find-file file)
          (font-lock-ensure)
          (redisplay t)
          (let ((buffer (get-file-buffer file)))
            (when (buffer-live-p buffer)
              (with-current-buffer buffer
                (set-buffer-modified-p nil))
              (kill-buffer buffer))))
      (when (file-exists-p file)
        (delete-file file)))))

(defun org-probe/scroll ()
  (goto-char (point-min))
  (dotimes (_ 20)
    (scroll-up 1)
    (redisplay t)))

(defun org-probe/typing ()
  (goto-char (point-min))
  (dotimes (_ org-probe/typing)
    (execute-kbd-macro (kbd "x"))
    (redisplay t)))

(defun org-probe/buffer-summary ()
  (with-current-buffer (get-file-buffer org-probe/file)
    (org-probe/emit
     (format "buffer\tchars=%d\tlines=%d\toverlays=%d\tmajor-mode=%S\n"
             (buffer-size)
             (line-number-at-pos (point-max))
             (length (overlays-in (point-min) (point-max)))
             major-mode))))

(defun org-probe/run ()
  (set-frame-size nil org-probe/width org-probe/height)
  (select-frame-set-input-focus (selected-frame))
  (raise-frame)
  (delete-other-windows)
  (switch-to-buffer "*scratch*")
  (when org-probe/warmup
    (org-probe/measure "warmup" #'org-probe/warmup))
  (org-probe/measure "open" (lambda () (find-file org-probe/file)))
  (with-current-buffer (get-file-buffer org-probe/file)
    (setq buffer-read-only t)
    (set-buffer-modified-p nil))
  (org-probe/measure "fontify" #'font-lock-ensure)
  (org-probe/measure "redisplay" #'org-probe/redisplay)
  (org-probe/measure "settle" (lambda () (sit-for 0.25)))
  (org-probe/measure "redisplay-cached" #'org-probe/redisplay)
  (with-current-buffer (get-file-buffer org-probe/file)
    (org-probe/measure "scroll-20" #'org-probe/scroll))
  (when (> org-probe/typing 0)
    (with-current-buffer (get-file-buffer org-probe/file)
      (setq buffer-read-only nil)
      (org-probe/measure "typing" #'org-probe/typing)
      (set-buffer-modified-p nil)))
  (org-probe/measure
   "reopen"
   (lambda ()
     (org-probe/kill-test-buffer)
     (find-file org-probe/file)))
  (org-probe/measure "reopen-redisplay" #'org-probe/redisplay)
  (org-probe/buffer-summary))

(condition-case error
    (progn
      (org-probe/run)
      (kill-emacs 0))
  (error
   (org-probe/emit (format "error\t%S\n" error))
   (kill-emacs 1)))

;;; org-open-probe.el ends here
