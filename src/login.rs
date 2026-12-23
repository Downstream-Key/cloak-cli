//! This computer's login. It's kept in the system keychain, one for each Cloak address.

use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use keyring::Entry;

use crate::agent;
use crate::api::{Api, Refused};
use crate::ui::{self, Style, paint};

/// For places without a keychain. Programs started by `cloak run` don't get it.
pub const TOKEN_VARIABLE: &str = "CLOAK_TOKEN";

fn entry(url: &str) -> Result<Entry> {
    Entry::new("cloak", url).map_err(|error| keychain(&error))
}

/// Its errors already say what caused them, so they aren't added as a cause again.
fn keychain(error: &keyring::Error) -> anyhow::Error {
    anyhow!("Could not use the system keychain. Unlock it, or set {TOKEN_VARIABLE}. ({error})")
}

fn saved(url: &str) -> Result<Option<String>> {
    match entry(url)?.get_password() {
        Ok(token) => Ok(Some(token)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(keychain(&error)),
    }
}

/// Cloak, signed in as this computer. Not for AIs: they get access of their own, which the
/// person chose, and this login can do all that the person can.
pub fn signed_in() -> Result<Api> {
    let api = Api::new(None)?;
    if agent::started_this() {
        return Err(api.refused("is_agent"));
    }
    let token = match std::env::var(TOKEN_VARIABLE) {
        Ok(token) if !token.is_empty() => Some(token),
        _ => saved(&api.url)?,
    };
    match token {
        Some(token) => Ok(api.with_token(token)),
        None => Err(api.refused("signed_out")),
    }
}

pub fn login(open_browser: bool) -> Result<()> {
    let api = Api::new(None)?;
    // Before asking anyone to approve something that couldn't be kept.
    let old = saved(&api.url)?;
    let name = gethostname::gethostname().to_string_lossy().into_owned();
    let name = name.trim_end_matches(".local");
    let request = api.start_sign_in(if name.is_empty() { "Computer" } else { name })?;
    if !request.url.starts_with(&format!("{}/", api.url)) {
        bail!("Cloak sent an unexpected address. Check CLOAK_URL.");
    }

    if *ui::FANCY {
        ui::start("Sign in to Cloak");
        ui::line("Open this page and check that the code matches:");
        ui::line(paint(Style::Violet, &request.url));
        ui::line("");
        ui::line(format!("Code  {}", paint(Style::Bold, &request.code)));
        ui::line("");
        ui::end(paint(Style::Grey, "Waiting for approval..."));
    } else {
        println!("Open this page and check that the code matches:\n");
        println!("  {}\n", request.url);
        println!("  Code: {}\n", request.code);
        println!("Waiting for approval...");
    }
    if open_browser {
        // Without a browser, as over SSH, they can still open it themselves.
        let _ = open::that_detached(&request.url);
    }
    let until = Instant::now() + Duration::from_secs(request.expires_in);
    let token = loop {
        sleep(Duration::from_secs(2));
        if let Some(token) = api.finish_sign_in(&request.secret)? {
            break token;
        }
        if Instant::now() > until {
            return Err(api.refused("request_gone"));
        }
    };

    let url = api.url.clone();
    let api = api.with_token(token.clone());
    if let Err(error) = entry(&url)?.set_password(&token) {
        // Nobody could use it, so don't leave it signed in.
        let _ = api.sign_out();
        return Err(keychain(&error));
    }
    if let Some(old) = old {
        let _ = Api::new(Some(old))?.sign_out();
    }
    ui::success(format!(
        "Signed in as {}",
        paint(Style::Bold, api.me()?.email)
    ));
    Ok(())
}

pub fn logout() -> Result<()> {
    let api = Api::new(None)?;
    let Some(token) = saved(&api.url)? else {
        ui::success("This computer is not signed in");
        return Ok(());
    };
    let url = api.url.clone();
    match api.with_token(token).sign_out() {
        Ok(()) => {}
        // Already signed out on the website.
        Err(error)
            if error
                .downcast_ref::<Refused>()
                .is_some_and(|r| r.code == "signed_out") => {}
        Err(error) => return Err(error),
    }
    entry(&url)?
        .delete_credential()
        .map_err(|error| keychain(&error))?;
    ui::success("Signed out");
    Ok(())
}
