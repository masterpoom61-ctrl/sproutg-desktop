use std::{env, fs, path::Path};

fn publish(path: &Path, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    if fs::read(path).ok().as_deref() != Some(content.as_ref()) {
        fs::write(path, content).unwrap();
    }
}

fn copy(src: &Path, dst: &Path) {
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let file = entry.path();
        let out = dst.join(entry.file_name());
        if file.is_dir() {
            copy(&file, &out);
            continue;
        }
        if file.ends_with("preload.js") || file.ends_with("preview.html") {
            continue;
        }
        match file.extension().and_then(|e| e.to_str()).unwrap_or("") {
            "html" => {
                let mut s = fs::read_to_string(&file).unwrap();
                // Only local documents receive a desktop API. No remote scripts or fonts.
                let a = s.find("content=\"default-src").unwrap();
                let b = a + s[a..].find("\">").unwrap();
                s.replace_range(a..b,"content=\"default-src 'self'; connect-src 'self' ipc: http://ipc.localhost https://ipc.localhost; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self'; object-src 'none'; frame-src 'none'; base-uri 'none'");
                s = s.replace("</head>", "<script src=\"./native.js\"></script>\n</head>");
                if file.ends_with("url.html") {
                    s = s.replace(
                        "Google-сессия хранится локально и не сбрасывается при обновлениях.",
                        "Войдите в Google в отдельном окне. Сеанс хранится на этом компьютере.",
                    );
                }
                publish(&out, s);
            }
            "js" => {
                let mut s = fs::read_to_string(&file).unwrap();
                if file.ends_with("url.js") {
                    s = s.replace("window.close()", "window.sproutgSettings.closeWindow()")
                }
                publish(&out, s);
            }
            "png" | "css" | "svg" => publish(&out, fs::read(&file).unwrap()),
            _ => {}
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=frontend");
    println!("cargo:rerun-if-changed=../assets");
    let adapter = fs::read_to_string("frontend/native.js").unwrap();
    for dir in ["renderer", "settings", "stats", "company", "pack", "shared"] {
        let source = Path::new("../src").join(dir);
        let dest = Path::new("ui/src").join(dir);
        println!("cargo:rerun-if-changed={}", source.display());
        copy(&source, &dest);
        if dir == "shared" {
            continue;
        }
        let preload = if dir == "renderer" {
            Path::new("../src/preload.js").to_owned()
        } else {
            source.join("preload.js")
        };
        println!("cargo:rerun-if-changed={}", preload.display());
        // Retain the public method signatures used by all four views.
        let bindings = fs::read_to_string(&preload).unwrap();
        let (_, body) = bindings.split_once('\n').unwrap();
        let api = body
            .replace("contextBridge.exposeInMainWorld", "expose")
            .replace("ipcRenderer.", "host.");
        assert!(!api.contains("require("));
        publish(
            &dest.join("native.js"),
            adapter.replace("/* LOCAL_BINDINGS */", &api),
        );
    }
    publish(
        Path::new("ui/assets/icon.png"),
        fs::read("../assets/icon.png").unwrap(),
    );
    println!("cargo:rerun-if-env-changed=SPROUTG_TEST_INDEX");
    for test_page in [
        "ui/testing/google.html",
        "ui/testing/frame.html",
        "ui/testing/service.html",
    ] {
        if Path::new(test_page).is_file() {
            fs::remove_file(test_page).unwrap();
        }
    }
    if env::var("PROFILE").unwrap() == "debug" {
        if let Ok(index) = env::var("SPROUTG_TEST_INDEX") {
            let contents = fs::read_to_string(&index).unwrap();
            assert!(contents.contains("SOURCE_BRIDGE") && !contents.contains("SHEET_ID"));
            println!("cargo:rerun-if-changed={index}");
            publish(
                Path::new("ui/testing/google.html"),
                r#"<!doctype html><iframe src="./frame.html"></iframe>"#,
            );
            // Reproduce HTML Service replacing the iframe after its initial load.
            publish(
                Path::new("ui/testing/frame.html"),
                r#"<!doctype html><script>
                    window.addEventListener('load',async()=>{
                      const page = await (await fetch('./service.html')).text();
                      document.open();
                      document.write(page);
                      document.close();
                    },{once:true});
                </script>"#,
            );
            let stub = fs::read_to_string("frontend/mock.js").unwrap();
            publish(
                Path::new("ui/testing/service.html"),
                contents.replace("<head>", &format!("<head><script>{stub}</script>")),
            );
        }
    }
    tauri_build::build()
}
