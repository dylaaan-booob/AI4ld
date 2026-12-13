use ai4ld_core::browser::DesktopHost;
use std::{
    env, fs,
    os::unix::{
        fs::{MetadataExt, symlink},
        net::UnixListener,
    },
    path::Path,
    process::Command,
};

fn isolated(test: impl FnOnce()) {
    if env::var_os("AI4LD_BROWSER_SAMPLE").is_some() {
        test();
        return;
    }
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .env_clear()
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("AI4LD_BROWSER_SAMPLE", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

const SOCKET: &str = ".ai4ld/browser.sock";

#[test]
fn host_reserves_only_its_instance_and_real_cache_and_preserves_replacements() {
    isolated(|| {
        let host = DesktopHost::claim().unwrap();
        let path = Path::new(SOCKET);
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            path.parent().unwrap().metadata().unwrap().mode() & 0o777,
            0o700
        );
        assert!(DesktopHost::claim().is_err());
        let data = ai4ld_core::app_dir().unwrap();
        fs::File::open(&data).unwrap().try_lock().unwrap();
        let cache = data.join("Chromium");
        let actual = data.join("actual");
        fs::rename(&cache, &actual).unwrap();
        symlink(&actual, &cache).unwrap();
        assert!(fs::File::open(&cache).unwrap().try_lock().is_err());
        fs::remove_file(path).unwrap();
        assert!(DesktopHost::claim().is_err());
        let live = UnixListener::bind(path).unwrap();
        let replacement = path.metadata().unwrap().ino();
        drop(host);
        assert!(DesktopHost::claim().is_err());
        assert_eq!(path.metadata().unwrap().ino(), replacement);
        drop(live);
        let host = DesktopHost::claim().unwrap();
        assert_eq!(host.root(), actual);
        fs::remove_file(path).unwrap();
        fs::write(path, "keep").unwrap();
        drop(host);
        assert!(DesktopHost::claim().is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "keep");
    })
}

#[test]
fn clients_see_only_a_ready_host_in_the_same_data_environment() {
    use ai4ld_core::browser::BrowserClient;
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };
    isolated(|| {
        let host = DesktopHost::claim().unwrap();
        let ready = Arc::new(AtomicBool::new(false));
        let flag = ready.clone();
        let service = host.service().unwrap();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let server = tokio::spawn(service.run(
                    move || std::future::ready(flag.load(Ordering::SeqCst)),
                    |_| async { unreachable!() },
                ));
                assert!(
                    tokio::time::timeout(Duration::from_millis(75), BrowserClient::existing())
                        .await
                        .is_err()
                );
                ready.store(true, Ordering::SeqCst);
                let client = BrowserClient::existing().await.unwrap();
                assert_eq!(client.pid(), std::process::id());
                assert_eq!(
                    client.instance(),
                    BrowserClient::existing().await.unwrap().instance()
                );
                let data = ai4ld_core::app_dir().unwrap();
                fs::rename(&data, data.with_extension("old")).unwrap();
                let error = client.reopen().await.unwrap_err();
                assert!(error.to_string().contains("数据"), "{error}");
                fs::create_dir(&data).unwrap();
                assert!(
                    BrowserClient::existing()
                        .await
                        .unwrap_err()
                        .to_string()
                        .contains("数据")
                );
                server.abort();
            });
    });
}

#[test]
fn lost_reopen_receipt_queries_the_original_host_without_replaying() {
    use ai4ld_core::browser::{BrowserClient, BrowserCommand, BrowserReply};
    use std::{
        io::{Read, Write},
        os::unix::{fs::PermissionsExt, net::UnixStream},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };
    isolated(|| {
        let host = DesktopHost::claim().unwrap();
        let service = host.service().unwrap();
        let actions = Arc::new(AtomicUsize::new(0));
        let count = actions.clone();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let server = tokio::spawn(service.run(
                    || std::future::ready(true),
                    move |cmd| {
                        assert!(matches!(cmd, BrowserCommand::Reopen));
                        count.fetch_add(1, Ordering::SeqCst);
                        std::future::ready(Ok(BrowserReply::Reopened))
                    },
                ));
                let client = BrowserClient::existing().await.unwrap();
                // Forward a full request to the actual host, but discard its reply.
                fs::rename(SOCKET, "original.sock").unwrap();
                let proxy = UnixListener::bind(SOCKET).unwrap();
                fs::set_permissions(SOCKET, fs::Permissions::from_mode(0o600)).unwrap();
                let loss = tokio::task::spawn_blocking(move || {
                    let (mut caller, _) = proxy.accept().unwrap();
                    let mut desktop = UnixStream::connect("original.sock").unwrap();
                    fn relay(from: &mut UnixStream, to: &mut UnixStream, n: usize) {
                        let mut data = vec![0; n];
                        from.read_exact(&mut data).unwrap();
                        to.write_all(&data).unwrap();
                    }
                    fn frame(from: &mut UnixStream, to: &mut UnixStream) {
                        let mut len = [0; 4];
                        from.read_exact(&mut len).unwrap();
                        to.write_all(&len).unwrap();
                        relay(from, to, u32::from_be_bytes(len) as usize)
                    }
                    relay(&mut desktop, &mut caller, 1);
                    relay(&mut caller, &mut desktop, 1);
                    frame(&mut desktop, &mut caller);
                    frame(&mut caller, &mut desktop);
                    desktop.read_exact(&mut [0; 4]).unwrap();
                    fs::rename("original.sock", SOCKET).unwrap();
                });
                client.reopen().await.unwrap();
                loss.await.unwrap();
                assert_eq!(actions.load(Ordering::SeqCst), 1);
                server.abort();
            });
    });
}

#[test]
fn a_failed_cold_start_is_reported_once_and_does_not_remove_unrelated_files() {
    use ai4ld_core::browser::BrowserClient;
    use std::os::unix::fs::PermissionsExt;
    isolated(|| {
        let exe = Path::new("Applications/AI4ld.app/Contents/MacOS/ai4ld-desktop");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(exe, b"#!/bin/sh\necho \"$1\" >> attempts\nexit 73\n").unwrap();
        fs::set_permissions(exe, fs::Permissions::from_mode(0o700)).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let err = runtime.block_on(BrowserClient::connect()).unwrap_err();
        assert!(err.to_string().contains("73"), "{err}");
        fs::write(SOCKET, "unrelated").unwrap();
        assert!(runtime.block_on(BrowserClient::connect()).is_err());
        assert_eq!(fs::read_to_string("attempts").unwrap(), "--background\n");
        assert_eq!(fs::read_to_string(SOCKET).unwrap(), "unrelated");
    });
}

// Launched by desktop/tests/host.py in a disposable HOME with its own bundle.
#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn desktop_caller() {
    use ai4ld_core::browser::BrowserClient;
    let home = std::env::home_dir().unwrap();
    assert!(home.join("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::connect().await.unwrap();
    println!("host {} {}", client.pid(), client.instance());
    if env::var_os("WAIT_FOR_RESTART").is_some() {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        assert!(
            client
                .reopen()
                .await
                .unwrap_err()
                .to_string()
                .contains("失效")
        );
    }
}

#[test]
fn a_wrong_version_is_rejected_before_any_browser_command() {
    use ai4ld_core::browser::BrowserClient;
    use std::io::{Read, Write};
    isolated(|| {
        drop(DesktopHost::claim().unwrap());
        let listener = UnixListener::bind(SOCKET).unwrap();
        let peer = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.write_all(&[255]).unwrap();
            assert_eq!(socket.read(&mut [0]).unwrap(), 0);
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let error = runtime.block_on(BrowserClient::connect()).unwrap_err();
        assert!(error.to_string().contains("版本"), "{error}");
        peer.join().unwrap();
    });
}
