use laravel::Application;

use crate::configure;

pub fn create() -> Application {
    configure().for_testing(env!("CARGO_MANIFEST_DIR")).create()
}
