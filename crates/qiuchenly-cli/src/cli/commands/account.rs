//! Handlers for account login, status, and logout commands.

use std::io;

use anyhow::{Result, bail};
use qiuchenly_store::account as store_account;

use crate::console::style;
use crate::service::account as account_service;

pub(crate) async fn login(username: &str, password_stdin: bool) -> Result<()> {
    let password = if password_stdin {
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        input.trim_end_matches(['\r', '\n']).to_owned()
    } else {
        rpassword::prompt_password("密码: ")?
    };
    if password.is_empty() {
        bail!("密码不能为空");
    }
    account_service::login(username, &password).await?;
    println!("已登录: {}", style::sanitize_single_line(username));

    Ok(())
}

pub(crate) async fn whoami() -> Result<()> {
    match store_account::status().await? {
        Some(username) => println!("{}", style::sanitize_single_line(&username)),
        None => println!("尚未登录"),
    }

    Ok(())
}

pub(crate) fn logout() -> Result<()> {
    account_service::logout()?;
    println!("已退出登录");

    Ok(())
}
