//! Yiff 'Em All's program: everything except the window.
pub mod bluesky;
pub mod e621;
pub mod furaffinity;
pub mod links;
pub mod outcomes;
pub mod pictures;
pub mod searches;
pub mod services;
pub mod settings;
pub mod socials;
pub mod storage;
pub mod telegram;
pub mod tweet_likes;
pub mod types;
pub mod versions;
pub mod downloads;
pub mod autofavorite;
pub mod chat;
pub mod hub;
pub mod checks;
pub mod duplicates;
pub mod jobs;
pub mod likes;
pub mod live;
pub mod lookup;
pub mod server;
pub mod shared;

#[cfg(test)]
mod testing;
#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod job_tests;
