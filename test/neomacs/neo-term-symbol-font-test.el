;;; neo-term-symbol-font-test.el --- Symbol font detection tests -*- lexical-binding: t; -*-

;; Run with Neomacs (and GNU Emacs, where `neo-term' is loadable):
;;   --batch -Q -l lisp/neo-term.el -l test/neomacs/neo-term-symbol-font-test.el \
;;   -f ert-run-tests-batch-and-exit
;;
;; `neo-term--symbol-font' runs on every terminal creation, and
;; `font-family-list' costs ~90 ms per call in the GUI, so detection is
;; computed once per session.  These tests pin the observable contract:
;; the same family is returned as an uncached scan would return, an explicit
;; user setting still wins and is never cached, and the enumeration happens
;; once.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'neo-term)

(defvar neo-term-symbol-font-test--families
  '("SF Mono" "Agave Nerd Font Mono" "Noto Sans CJK")
  "Families the stubbed `font-family-list' reports.")

(defvar neo-term-symbol-font-test--calls 0
  "How many times the stub enumerares the font families.")

(defmacro neo-term-symbol-font-test--with-families (families &rest body)
  "Run BODY with `font-family-list' stubbed to FAMILIES."
  (declare (indent 1))
  `(let ((neo-term-symbol-font nil)
         (neo-term--symbol-font-cache :neo-term-unset))
     (setq neo-term-symbol-font-test--calls 0)
     (cl-letf (((symbol-function 'font-family-list)
                (lambda (&rest _)
                  (cl-incf neo-term-symbol-font-test--calls)
                  ,families)))
       ,@body)))

(ert-deftest neo-term-symbol-font-detects-the-icon-family ()
  (neo-term-symbol-font-test--with-families '("SF Mono" "Agave Nerd Font Mono")
    (should (equal (neo-term--symbol-font) "Agave Nerd Font Mono"))))

(ert-deftest neo-term-symbol-font-enumerates-once-per-session ()
  (neo-term-symbol-font-test--with-families '("SF Mono" "Agave Nerd Font Mono")
    (let ((first (neo-term--symbol-font))
          (second (neo-term--symbol-font)))
      ;; A second terminal creation must not pay for another enumeration,
      ;; and must resolve to the same family as the first.
      (should (equal first second))
      (should (= neo-term-symbol-font-test--calls 1)))))

(ert-deftest neo-term-symbol-font-falls-back-to-nil-and-caches-it ()
  (neo-term-symbol-font-test--with-families '("SF Mono" "Noto Sans CJK")
    (should-not (neo-term--symbol-font))
    (should-not (neo-term--symbol-font))
    (should (= neo-term-symbol-font-test--calls 1))))

(ert-deftest neo-term-symbol-font-explicit-setting-wins-and-is-not-cached ()
  (neo-term-symbol-font-test--with-families '("SF Mono" "Agave Nerd Font Mono")
    (let ((neo-term-symbol-font "my-icons"))
      (should (equal (neo-term--symbol-font) "my-icons"))
      (should (equal (neo-term--symbol-font) "my-icons"))
      (should (= neo-term-symbol-font-test--calls 0))
      ;; Clearing the setting falls back to detection, which still enumerates.
      (setq neo-term-symbol-font nil)
      (should (equal (neo-term--symbol-font) "Agave Nerd Font Mono"))
      (should (= neo-term-symbol-font-test--calls 1)))))

(provide 'neo-term-symbol-font-test)
;;; neo-term-symbol-font-test.el ends here
