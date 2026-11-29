use gpui::TestAppContext;
use std::{cell::RefCell, ffi::OsString, path::PathBuf, rc::Rc};
use yard_shell as shell;

fn file_url(path: &std::path::Path) -> String {
    url::Url::from_file_path(path).unwrap().into()
}

#[test]
fn arguments_distinguish_document_paths_and_product_urls() {
    let cwd = std::env::current_dir().unwrap();
    let system_file = cwd.join("a note #1.labnote");
    let arguments = [
        "dev",
        "--ignored.labnote",
        "-psn_0_123",
        "nested/note.labnote",
        "yardlab://notes/open",
        "other:scheme.labnote",
        &file_url(&system_file),
        "--",
        "-literal.labnote",
        "dev",
    ]
    .map(OsString::from);
    let (urls, paths) = shell::classify_arguments(arguments, "yardlab", &cwd);
    assert_eq!(urls, ["yardlab://notes/open"]);
    assert_eq!(
        paths,
        [
            cwd.join("nested/note.labnote"),
            cwd.join("other:scheme.labnote"),
            system_file,
            cwd.join("-literal.labnote"),
            cwd.join("dev"),
        ]
    );
    let (_, paths) =
        shell::classify_arguments(["note.labnote", "dev"].map(OsString::from), "yardlab", &cwd);
    assert_eq!(paths, [cwd.join("note.labnote"), cwd.join("dev")]);
}

#[cfg(windows)]
#[test]
fn drive_paths_win_over_a_one_letter_url_scheme() {
    let cwd = std::env::current_dir().unwrap();
    let (urls, paths) = shell::classify_arguments(
        [r"C:\x.labnote", "C:/y.labnote", "c:notes/open"].map(OsString::from),
        "c",
        &cwd,
    );
    assert_eq!(urls, ["c:notes/open"]);
    assert_eq!(
        paths,
        [
            PathBuf::from(r"C:\x.labnote"),
            PathBuf::from("C:/y.labnote")
        ]
    );
}

#[gpui::test]
fn mixed_version_one_message_arrives_split(cx: &mut TestAppContext) {
    let cwd = std::env::current_dir().unwrap();
    let relative = "an unsaved note #1.labnote";
    let expected = cwd.join(relative);
    let arguments = vec!["yardlab://notes/open?x=1".to_owned(), file_url(&expected)];

    // On Linux exercise the second launch and its real datagram before
    // handing the received bytes to the main-thread receiver.
    #[cfg(target_os = "linux")]
    let request = {
        use std::{
            os::unix::{fs::PermissionsExt, net::UnixDatagram},
            time::Duration,
        };
        let home = tempfile::tempdir().unwrap();
        let paths = yard_paths::Paths::under(home.path());
        std::fs::create_dir_all(paths.instance_dir()).unwrap();
        std::fs::set_permissions(paths.data_dir(), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(paths.instance_dir(), std::fs::Permissions::from_mode(0o700))
            .unwrap();
        let socket = UnixDatagram::bind(paths.instance_socket()).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();

        let (instance, _) = shell::start_instance(
            &paths,
            "test.yard.file-instance",
            ["dev", &arguments[0], relative].map(OsString::from),
            "yardlab",
        );
        assert!(matches!(instance, shell::Instance::Forwarded));
        let mut buffer = vec![0; shell::MAX_REQUEST_LEN];
        let size = socket.recv(&mut buffer).unwrap();
        buffer.truncate(size);
        buffer
    };
    #[cfg(not(target_os = "linux"))]
    let request = shell::encode_request(&arguments).unwrap();

    assert_eq!(request[0], 1);
    let mut wire = shell::decode_request(&request).unwrap();
    wire.sort();
    let mut expected_wire = arguments.clone();
    expected_wire.sort();
    assert_eq!(wire, expected_wire);

    let urls = Rc::new(RefCell::new(Vec::<String>::new()));
    let files = Rc::new(RefCell::new(Vec::<PathBuf>::new()));
    let (send, receive) = futures::channel::mpsc::unbounded();
    let _notes = cx.update(|cx| {
        yard_ui::init(cx);
        shell::set_url_scheme(cx, "yardlab");
        let notes = shell::Extension::new(cx, "notes").unwrap();
        let received = urls.clone();
        notes.on_open_url(cx, move |url, _| received.borrow_mut().push(url.to_owned()));
        let received = files.clone();
        notes.on_open_files(cx, &["labnote"], move |paths, _| {
            received.borrow_mut().extend_from_slice(paths)
        });
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        shell::handle_instance_requests(cx, receive, "yardlab");
        notes
    });
    send.unbounded_send(request).unwrap();
    cx.run_until_parked();
    assert_eq!(*urls.borrow(), [arguments[0].clone()]);
    assert!(expected.is_absolute());
    assert_eq!(*files.borrow(), [expected]);
}

#[test]
fn empty_arguments_are_ignored_and_psn_after_double_dash_is_a_path() {
    let cwd = std::env::current_dir().unwrap();
    let (urls, paths) = shell::classify_arguments(
        ["dev", "", "-psn_0_123", "--", "", "-psn_0_456"].map(OsString::from),
        "yardlab",
        &cwd,
    );
    assert!(urls.is_empty());
    assert_eq!(paths, [cwd.join("-psn_0_456")]);
}
