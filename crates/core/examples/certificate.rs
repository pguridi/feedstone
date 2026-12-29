//! Shows whether a sync server at home is reached over `https`, to try a certificate by hand.
//!
//! Usage: `cargo run -p feedstone-core --example certificate -- <https address>`
//!
//! It logs in with a made-up name and password. `docs/research/google-reader-servers.md` has the steps.

use std::error::Error;

use feedstone_core::fetch::{Account, FetchError, ServerError, ServerFetcher};
use feedstone_core::sync::protocol::feeds;
use url::Url;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let address = std::env::args().nth(1);
    let address = Url::parse(&address.ok_or("usage: certificate <https address>")?)?;
    if address.scheme() != "https" {
        return Err("only https has a certificate".into());
    }
    let account = Account {
        name: "nobody".to_owned(),
        password: "nothing".to_owned(),
    };
    let server = ServerFetcher::new(address, true, account)?;
    match server.ask(&feeds()).await {
        Err(ServerError::Fetch(FetchError::Network)) => {
            println!("NOT REACHED: no server, or its certificate was not accepted");
        }
        Err(ServerError::Fetch(error)) => println!("NOT KNOWN: {error}"),
        // Whatever it says, it was heard over TLS.
        _ => println!("ACCEPTED: the server answered over https"),
    }
    Ok(())
}
