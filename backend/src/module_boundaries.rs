//! The modules kept ready to become crates of their own: each may use std,
//! its own dependencies, itself and the modules listed with it, never the
//! rest of the app.

/// Each such module and the crate modules it may use besides itself.
const MODULES: &[(&str, &[&str])] = &[
    ("pdb", &[]),
    ("edb", &["pdb"]),
    ("anlz", &["mp3_frame", "atomic_write"]),
    ("mp3_frame", &[]),
    ("atomic_write", &[]),
    ("engine", &["atomic_write"]),
    ("analysis", &[]),
    ("audio", &["mp3_frame"]),
];

/// The path prefix searched for, built so this file doesn't match it.
const CRATE_PATH: &str = concat!("crate", "::");

/// Every crate path in code (not comments) in `path`, a module's file or
/// folder, that leads outside `allowed`.
fn app_paths(path: &std::path::Path, allowed: &[&str], out: &mut Vec<String>) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).expect("read module dir") {
            app_paths(&entry.expect("dir entry").path(), allowed, out);
        }
        return;
    }
    if path.extension().is_none_or(|ext| ext != "rs") {
        return;
    }
    let text = std::fs::read_to_string(path).expect("read source");
    for (number, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let mut rest = line;
        while let Some(at) = rest.find(CRATE_PATH) {
            rest = &rest[at + CRATE_PATH.len()..];
            if !allowed.iter().any(|module| rest.starts_with(module)) {
                out.push(format!(
                    "{}:{}: {}",
                    path.display(),
                    number + 1,
                    line.trim()
                ));
            }
        }
    }
}

#[test]
fn crate_ready_modules_use_nothing_from_the_rest_of_the_app() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    for (module, uses) in MODULES {
        let allowed = std::iter::once(*module)
            .chain(uses.iter().copied())
            .collect::<Vec<_>>();
        let dir = src.join(module);
        let path = if dir.is_dir() {
            dir
        } else {
            src.join(format!("{module}.rs"))
        };
        assert!(path.is_file() || path.is_dir(), "no module {module}");
        app_paths(&path, &allowed, &mut found);
    }
    assert!(
        found.is_empty(),
        "These modules are kept ready to become crates of their own: each may use \
         std, itself, its own dependencies and the modules `MODULES` lists for it, \
         never the rest of the app. Move what it needs into the module, or leave \
         the decision to the caller:\n{}",
        found.join("\n")
    );
}
