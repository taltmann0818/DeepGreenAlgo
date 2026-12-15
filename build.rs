fn main() {
    // Compile only the pinned skill guides and their Markdown references.
    // The model never resolves a path on the host or runs a helper script.
    let mut docs = Vec::new();
    for name in [
        "wandb-primary",
        "wandb-autoresearch",
        "wandb-eval-tables",
        "weave-instrument",
        "agentlens-tracing-instrument",
    ] {
        docs.push(format!("{name}/SKILL.md"));
        let refs = format!(".agents/skills/{name}/references");
        println!("cargo:rerun-if-changed={refs}");
        for entry in std::fs::read_dir(refs).expect("missing skill references") {
            let entry = entry.unwrap();
            let file = entry.file_name().into_string().unwrap();
            if entry.file_type().unwrap().is_file() && file.ends_with(".md") {
                docs.push(format!("{name}/references/{file}"));
            }
        }
    }
    docs.sort();
    let mut catalog = String::from("&[\n");
    for doc in docs {
        let path = format!("/.agents/skills/{doc}");
        println!("cargo:rerun-if-changed=.{path}");
        catalog.push_str(&format!(
            "({doc:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {path:?}))),\n"
        ));
    }
    catalog.push(']');
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("wandb_skills.rs"), catalog).unwrap();

    println!("cargo:rerun-if-changed=ui/deepgreen.ico");
    #[cfg(target_os = "windows")]
    {
        if std::path::Path::new("ui/deepgreen.ico").exists() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("ui/deepgreen.ico");
            let _ = res.compile();
        }
    }
}
