//! Motor de Lupa: recorre carpetas, extrae el texto de los archivos, lo guarda
//! en un índice local y responde búsquedas. No sabe nada de ventanas.

pub mod config;
pub mod extract;
pub mod index;
pub mod kind;
pub mod ocr;
pub mod paths;
pub mod preview;
pub mod process;
pub mod query;
pub mod search;
pub mod store;
pub mod text;

pub use config::Config;
pub use index::{Engine, Status};
pub use kind::Kind;
pub use query::Query;
pub use store::Store;
