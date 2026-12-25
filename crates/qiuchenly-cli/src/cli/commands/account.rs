//! Handlers for account login, status, and logout commands.

use std::io;

use anyhow::{Result, bail};
use qiuchenly_store::account;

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
    account::login(username, &password).await?;
    println!("已登录: {username}");

    Ok(())
}

pub(crate) async fn whoami() -> Result<()> {
    match account::status().await? {
        Some(username) => println!("{username}"),
        None => println!("尚未登录"),
    }

    Ok(())
}

pub(crate) fn logout() -> Result<()> {
    account::logout()?;
    println!("已退出登录");

    Ok(())
}
