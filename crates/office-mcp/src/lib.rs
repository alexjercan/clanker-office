//! The local servers of an office: the MCP server for the agents of one floor, and the browser review bridge.

pub mod browser;
mod http;
mod rpc;
pub mod server;
pub mod tools;

pub use server::Server;
