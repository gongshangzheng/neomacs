//! Oracle parity tests for GNU `locate-file` and `locate-file-internal`.
//!
//! GNU exposes `locate-file` from `lisp/files.el`, backed by
//! `locate-file-internal` in `src/lread.c` via `openp`.  Important observable
//! behavior includes optional suffixes, nil path entries using
//! `default-directory`, callable predicates filtering candidates, directory
//! rejection unless the predicate returns `dir-ok`, and the public two-argument
//! `locate-file` call where suffixes defaults to nil.

use crate::common::assert_oracle_parity;
use crate::common::return_if_neovm_enable_oracle_proptest_not_set;

#[test]
fn oracle_locate_file_suffix_path_predicate_and_arity_edges() {
    return_if_neovm_enable_oracle_proptest_not_set!();

    let form = r#"
(let* ((root (make-temp-file "neomacs-oracle-locate-file-" t))
       (d1 (expand-file-name "d1" root))
       (d2 (expand-file-name "d2" root))
       (default-directory (file-name-as-directory d1)))
  (unwind-protect
      (progn
        (make-directory d1)
        (make-directory d2)
        (write-region "plain" nil (expand-file-name "plain" d1) nil 'silent)
        (write-region "el" nil (expand-file-name "tool.el" d1) nil 'silent)
        (write-region "elc" nil (expand-file-name "tool.elc" d2) nil 'silent)
        (write-region "txt" nil (expand-file-name "tool.txt" d2) nil 'silent)
        (make-directory (expand-file-name "adir" d1))
        (let ((rel (lambda (file)
                     (and file (file-relative-name file root)))))
          (list
           ;; GNU `locate-file` accepts two required args; nil suffixes means
           ;; the empty suffix list.
           (funcall rel (locate-file "plain" (list d1)))
           (funcall rel (locate-file "tool" (list d2 d1) '(".el" ".elc")))
           (funcall rel (locate-file-internal "tool" (list d2 d1) '(".txt" ".el")))
           ;; A nil PATH element is expanded against `default-directory`.
           (funcall rel (locate-file "plain" (list nil) nil))
           ;; Callable predicates can reject existing candidates.
           (locate-file "plain" (list d1) nil (lambda (_file) nil))
           (funcall rel
                    (locate-file "plain" (list d1) nil
                                 (lambda (file)
                                   (and (string-match-p "plain\\'" file)
                                        t))))
           ;; Directories are skipped unless the predicate returns `dir-ok`.
           (locate-file "adir" (list d1) nil)
           (locate-file "adir" (list d1) nil #'file-directory-p)
           (funcall rel
                    (locate-file "adir" (list d1) nil
                                 (lambda (file)
                                   (and (file-directory-p file) 'dir-ok))))
           (condition-case err
               (locate-file)
             (error (list (car err) (cdr err))))
           (condition-case err
               (locate-file 42 nil)
             (error (list (car err) (cdr err))))
           (condition-case err
               (locate-file "x" 42)
             (error (list (car err) (cdr err))))
           (condition-case err
               (locate-file "x" nil '(42))
             (error (list (car err) (cdr err)))))))
    (delete-directory root t)))
"#;

    let expect = expect_test::expect![[
        r#""OK (\"d1/plain\" \"d2/tool.elc\" \"d2/tool.txt\" \"d1/plain\" nil \"d1/plain\" nil nil \"d1/adir\" (wrong-number-of-arguments ((2 . 4) 0)) (wrong-type-argument (stringp 42)) nil (wrong-type-argument (stringp 42)))""#
    ]];
    crate::common::assert_oracle_parity_expect(form, expect);
}

#[test]
fn oracle_load_and_locate_file_expand_tilde_from_dynamic_home() {
    return_if_neovm_enable_oracle_proptest_not_set!();

    let form = r#"
(let* ((root (make-temp-file "neomacs-oracle-tilde-home-" t))
       (dot-emacs (expand-file-name ".emacs.d" root))
       (custom (expand-file-name "custom.el" dot-emacs))
       (lib (expand-file-name "lib" root))
       (mod-el (expand-file-name "gh969-mod.el" lib))
       (feat-el (expand-file-name "gh969-feat.el" dot-emacs)))
  (unwind-protect
      (progn
        (make-directory dot-emacs)
        (make-directory lib)
        (write-region "(setq neomacs-oracle-gh969-custom 'loaded)\n" nil custom nil 'silent)
        (write-region "(setq neomacs-oracle-gh969-mod 'loaded)\n" nil mod-el nil 'silent)
        (write-region "(provide 'neomacs-oracle-gh969-feat)\n" nil feat-el nil 'silent)
        (let* ((process-environment (cons (concat "HOME=" root) process-environment))
               (user-emacs-directory "~/.emacs.d/")
               (custom-file (concat user-emacs-directory "custom.el"))
               (load-path (cons "~/lib" load-path)))
          (makunbound 'neomacs-oracle-gh969-custom)
          (makunbound 'neomacs-oracle-gh969-mod)
          (list
           :exists (file-exists-p custom-file)
           :loc-nil (equal (locate-file custom-file nil) custom)


// UNATTESTED: no pinned GNU oracle is available in this checkout.  These
// snapshots exercise the integer-predicate path against the GNU 31.1
// `openp` source contract; they are not an oracle run.
#[test]
fn locate_file_integer_predicate_dynamic_permissions_and_directory_edges() {
    let form = r#"
(let* ((root (make-temp-file "neomacs-locate-integer-" t))
       (d (expand-file-name "d" root))
       (adir (expand-file-name "adir" d))
       (exe (expand-file-name "exe" d))
       (plain (expand-file-name "plain" d))
       (rel (lambda (file) (and file (file-relative-name file root)))))
  (unwind-protect
      (progn
        (make-directory d)
        (make-directory adir)
        (write-region "exe" nil exe nil 'silent)
        (write-region "plain" nil plain nil 'silent)
        (set-file-modes exe #o755)
        (set-file-modes plain #o644)
        (list
         (funcall rel (locate-file "exe" (list d) nil 1))
         (funcall rel (locate-file "plain" (list d) nil 1))
         (funcall rel (locate-file "plain" (list d) nil 4))
         (locate-file "adir" (list d) nil 1)
         (progn (delete-file exe)
                (locate-file "exe" (list d) nil 1))
         (progn (write-region "exe" nil exe nil 'silent)
                (set-file-modes exe #o755)
                (funcall rel (locate-file "exe" (list d) nil 1)))
         (funcall rel (locate-file "exe" (list d d) nil 1))))
    (delete-directory root t)))
"#;

    let expect =
        expect_test::expect![[r#""OK (\"d/exe\" nil \"d/plain\" nil nil \"d/exe\" \"d/exe\")""#]];
    crate::common::assert_oracle_parity_expect(form, expect);
}

#[test]
fn locate_file_integer_predicate_does_not_call_candidate_file_handler() {
    let form = r#"
(let* ((root (make-temp-file "neomacs-locate-handler-" t))
       (d (expand-file-name "d" root))
       (exe (expand-file-name "exe" d))
       (handler-ops nil)
       (handler (lambda (operation &rest args)
                  (push operation handler-ops)
                  (if (eq operation 'expand-file-name)
                      (let ((file-name-handler-alist nil))
                        (apply #'expand-file-name args))
                    (error "handler-called"))))
       (handler-regexp (concat "\\`" (regexp-quote exe) "\\'")))
  (unwind-protect
      (progn
        (make-directory d)
        (write-region "exe" nil exe nil 'silent)
        (set-file-modes exe #o755)
        (let ((found nil))
          (let ((file-name-handler-alist
                 (cons (cons handler-regexp handler) file-name-handler-alist)))
            (setq found (locate-file "exe" (list d) nil 1)))
          (list (and found (file-relative-name found root))
                (nreverse handler-ops))))
    (delete-directory root t)))
"#;

    let expect = expect_test::expect![[r#""OK (\"d/exe\" (expand-file-name))""#]];
    crate::common::assert_oracle_parity_expect(form, expect);
}
