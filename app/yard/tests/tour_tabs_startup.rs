#![cfg(feature = "dev")]

// The child exits in preparation, before GPUI or any native application starts.
#[test]
fn migration_preparation_is_traced_through_the_startup_path() {
    const CHILD: &str = "YARD_TEST_MIGRATION_STARTUP_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let stopped = std::panic::catch_unwind(|| {
            yard_app::dev::run_with_preparation(
                yard::startup::application(),
                &[],
                |_, _| vec![],
                &[],
                |product| {
                    migrate_tour::init(product);
                    std::panic::resume_unwind(Box::new(()));
                },
            )
        });
        assert!(stopped.is_err());
        return;
    }
    let home = std::env::temp_dir().join(format!(
        "yard-migration-startup-test-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let product = yard::startup::application().product;
    for _ in 0..20 {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "migration_preparation_is_traced_through_the_startup_path",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env(product.home_variable(), &home)
            .env(product.lifecycle_variable(), "trace")
            .env("MIGRATE_TOUR", "newer")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let trace = String::from_utf8_lossy(&output.stderr);
        assert!(
            trace.contains("migrate-tour-init"),
            "preparation must run after tracing starts: {trace}"
        );
        assert!(trace.find("app-startup").unwrap() < trace.find("migrate-tour-init").unwrap());
    }
    let state = yard_paths::Paths::under(&home).state_file();
    assert!(std::fs::read_to_string(state).unwrap().contains("99"));
    std::fs::remove_dir_all(home).unwrap();
}
