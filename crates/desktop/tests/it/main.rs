//! The tests of the app, in one program: each program links everything again. Those that need the main
//! thread have programs of their own beside this folder.

#[path = "../common/mod.rs"]
mod common;

mod ai;
mod articles;
mod catalogue;
mod commands;
mod config;
mod crash;
mod discover;
mod feeds;
mod folders;
mod home;
mod life;
mod links;
mod login;
mod mornings;
mod opml;
mod pictures;
mod replace;
mod search;
mod sources;
mod sync;
mod topics;
mod updates;
mod versions;
mod web;
