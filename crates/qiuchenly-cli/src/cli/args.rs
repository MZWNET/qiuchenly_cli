//! `clap` argument and subcommand definitions for `qiuchenly`.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::console::style::ColorMode;

/// CLI choices for controlling ANSI color output.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorChoice {
    /// Enable color only on a TTY when `NO_COLOR` is unset or empty.
    Auto,
    /// Always emit ANSI colors.
    Always,
    /// Never emit ANSI colors.
    Never,
}

impl From<ColorChoice> for ColorMode {
    fn from(choice: ColorChoice) -> Self {
        match choice {
            ColorChoice::Auto => Self::Auto,
            ColorChoice::Always => Self::Always,
            ColorChoice::Never => Self::Never,
        }
    }
}

/// Top-level command-line interface definition.
#[derive(Parser)]
#[command(name = "qiuchenly", version, about = "秋城落叶应用商店命令行客户端")]
pub(crate) struct Cli {
    /// Control ANSI color output across CLI and TUI rendering.
    #[arg(
        long,
        global = true,
        value_enum,
        default_value_t = ColorChoice::Auto,
        help = "控制终端颜色输出"
    )]
    pub(super) color: ColorChoice,
    /// Optional subcommand; omitting it launches the TUI on interactive terminals.
    #[command(subcommand)]
    pub(super) command: Option<Command>,
}

/// Pagination parameters for catalog browsing commands.
#[derive(Args, Clone, Copy, Debug)]
pub(crate) struct PageArgs {
    /// One-based page index.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
    pub(crate) page: u32,
    /// Maximum number of entries per page.
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..))]
    pub(crate) limit: u32,
}

/// Download transport configuration.
#[derive(Args, Debug)]
pub(crate) struct TransferArgs {
    /// Path to the `aria2c` executable.
    #[arg(long, default_value = "aria2c", help = "指定 aria2c 程序路径")]
    pub(crate) aria2c: PathBuf,
}

/// Output directory and transfer options for downloads.
#[derive(Args, Debug)]
pub(crate) struct OutputArgs {
    /// Optional download directory overriding configuration.
    #[arg(short = 'o', long, help = "指定下载目录，默认使用配置中的目录")]
    pub(crate) output_dir: Option<PathBuf>,
    /// Download transport flags.
    #[command(flatten)]
    pub(crate) transfer: TransferArgs,
}

/// Confirmation and preview flags for uninstall/cleanup operations.
#[derive(Args, Debug)]
pub(crate) struct SelectionArgs {
    /// Skip interactive confirmation and select high-confidence unshared items.
    #[arg(short, long)]
    pub(super) yes: bool,
    /// Preview planned deletions without removing files.
    #[arg(long)]
    pub(super) dry_run: bool,
}

/// Optional store channel override.
#[derive(Args, Debug)]
pub(crate) struct ChannelArgs {
    /// Named API channel overriding the persisted active channel.
    #[arg(long, help = "指定商店渠道，默认使用当前激活渠道")]
    pub(crate) channel: Option<String>,
}

/// Arguments shared by package installation.
#[derive(Args, Debug)]
pub(crate) struct InstallArgs {
    /// Bundle identifier, display name, or Adobe SAP code.
    pub(crate) app: String,
    /// Explicit version override.
    #[arg(long)]
    pub(crate) version: Option<String>,
    /// Allow beta releases when selecting automatically.
    #[arg(long, help = "自动选择版本时包含测试版")]
    pub(crate) beta: bool,
    /// Install a precracked package instead of the official build.
    #[arg(long, help = "下载并安装预破解包，默认使用官方包")]
    pub(crate) precracked: bool,
    /// Destination directory for installed `.app` bundles.
    #[arg(long, default_value = "/Applications", help = "指定应用安装目录")]
    pub(crate) appdir: PathBuf,
    /// Retain downloaded archives or staging directories after installation.
    #[arg(long, help = "安装后保留下载的文件")]
    pub(crate) keep_download: bool,
    /// Optional Adobe installer language code.
    #[arg(
        long,
        value_name = "LANGUAGE",
        help = "Adobe 安装语言（例如 en_US、zh_CN），默认 en_US"
    )]
    pub(crate) language: Option<String>,
    /// Download transport flags.
    #[command(flatten)]
    pub(crate) transfer: TransferArgs,
    /// Channel override flags.
    #[command(flatten)]
    pub(crate) channel: ChannelArgs,
}

/// Arguments passed when launching the interactive TUI explicitly.
#[derive(Args, Debug)]
pub(crate) struct TuiArgs {
    /// Destination directory for installed `.app` bundles.
    #[arg(long, default_value = "/Applications", help = "指定应用安装目录")]
    pub(crate) appdir: PathBuf,
    /// Retain downloaded archives or staging directories after installation.
    #[arg(long, help = "安装后保留下载的文件")]
    pub(crate) keep_download: bool,
    /// Skip interactive confirmation when applying queued transactions.
    #[arg(short, long, help = "跳过执行确认提示")]
    pub(crate) yes: bool,
    /// Preview queued transactions without modifying the system.
    #[arg(long, help = "仅预览待执行变更，不实际修改系统")]
    pub(crate) dry_run: bool,
    /// Download transport flags.
    #[command(flatten)]
    pub(crate) transfer: TransferArgs,
    /// Channel override flags.
    #[command(flatten)]
    pub(crate) channel: ChannelArgs,
}

/// Available `qiuchenly` subcommands.
#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// 启动交互式 TUI 界面
    Tui(TuiArgs),
    /// 搜索商店应用
    Search {
        /// Search keyword.
        query: String,
        /// Pagination flags.
        #[command(flatten)]
        page: PageArgs,
        /// Channel override flags.
        #[command(flatten)]
        channel: ChannelArgs,
    },
    /// 浏览应用分类
    Categories {
        /// Optional category key to list applications within.
        key: Option<String>,
        /// Optional keyword filter inside the selected category.
        #[arg(long, requires = "key")]
        query: Option<String>,
        /// Pagination flags.
        #[command(flatten)]
        page: PageArgs,
        /// Channel override flags.
        #[command(flatten)]
        channel: ChannelArgs,
    },
    /// 查看应用详情
    Info {
        /// Bundle identifier, display name, or Adobe SAP code.
        app: String,
        /// Print all official versions instead of the first five.
        #[arg(long, help = "显示全部官方版本，默认显示前五个")]
        versions: bool,
        /// Channel override flags.
        #[command(flatten)]
        channel: ChannelArgs,
    },
    /// 列出已安装应用
    List {
        /// Include all local applications rather than only store entries.
        #[arg(long, help = "列出所有本地应用，默认只列出商店中的已安装应用")]
        all: bool,
        /// Channel override flags.
        #[command(flatten)]
        channel: ChannelArgs,
    },
    /// 查看已安装应用的商店更新
    Outdated {
        /// Optional list of specific installed apps to check.
        #[arg(value_name = "APP")]
        apps: Vec<String>,
        /// Include beta releases during update checks.
        #[arg(long, help = "自动选择版本时包含测试版")]
        beta: bool,
        /// Channel override flags.
        #[command(flatten)]
        channel: ChannelArgs,
    },
    /// 查看热门下载
    Popular {
        /// Channel override flags.
        #[command(flatten)]
        channel: ChannelArgs,
    },
    /// 下载应用或输出下载链接
    Download {
        /// Bundle identifier or display name.
        app: String,
        /// Explicit version override.
        #[arg(long)]
        version: Option<String>,
        /// Include beta releases when selecting automatically.
        #[arg(long, help = "自动选择版本时包含测试版")]
        beta: bool,
        /// Download a precracked package instead of the official build.
        #[arg(long, help = "下载预破解包，默认下载官方包")]
        precracked: bool,
        /// Print the resolved download URL without downloading.
        #[arg(
            long,
            conflicts_with = "output_dir",
            help = "仅输出下载链接，不下载文件"
        )]
        url: bool,
        /// Output directory and transfer flags.
        #[command(flatten)]
        output: OutputArgs,
        /// Channel override flags.
        #[command(flatten)]
        channel: ChannelArgs,
    },
    /// 下载并安装应用
    Install(InstallArgs),
    /// 卸载应用并清理残留
    Uninstall {
        /// Bundle identifier or `.app` path to uninstall.
        target: String,
        /// Selection and preview flags.
        #[command(flatten)]
        selection: SelectionArgs,
    },
    /// 清理残留或孤儿文件
    Cleanup {
        /// Optional bundle identifier whose leftovers should be scanned.
        bundle_id: Option<String>,
        /// Selection and preview flags.
        #[command(flatten)]
        selection: SelectionArgs,
    },
    /// 查看卸载历史
    History {
        /// Number of most recent entries to skip.
        #[arg(long, default_value_t = 0)]
        offset: u64,
        /// Maximum number of history entries to display.
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u64).range(1..))]
        limit: u64,
    },
    /// 登录商店账户
    Login {
        /// Account username.
        username: String,
        /// Read password from stdin instead of an interactive hidden prompt.
        #[arg(long, help = "从标准输入读取密码，仅去除末尾换行符")]
        password_stdin: bool,
    },
    /// 查看当前账户
    Whoami,
    /// 退出登录
    Logout,
    /// 管理商店渠道
    Channel {
        /// Channel subcommand.
        #[command(subcommand)]
        action: ChannelAction,
    },
    /// 管理卸载规则
    Rules {
        /// Rules subcommand.
        #[command(subcommand)]
        action: RulesAction,
    },
    /// 注入、还原、列出或更新支持的应用
    Inject {
        /// Bundle identifiers to inject or restore.
        #[arg(
            required_unless_present_any = ["list", "update"],
            conflicts_with_all = ["list", "update"]
        )]
        app: Vec<String>,
        /// Restore original `.backup` binaries instead of injecting.
        #[arg(long, requires = "app", conflicts_with_all = ["list", "update"])]
        restore: bool,
        /// List apps supported by the cached injection configuration.
        #[arg(long, conflicts_with = "update")]
        list: bool,
        /// Download and refresh the cached injection configuration.
        #[arg(long)]
        update: bool,
        /// Download transport flags.
        #[command(flatten)]
        transfer: TransferArgs,
    },
}

/// Subcommands under `qiuchenly channel`.
#[derive(Subcommand, Debug)]
pub(crate) enum ChannelAction {
    /// 列出渠道
    List,
    /// 添加自定义渠道
    Add {
        /// Custom channel name.
        name: String,
        /// HTTP(S) API base URL.
        #[arg(value_name = "BASE_URL")]
        base_url: String,
    },
    /// 移除自定义渠道
    Remove {
        /// Custom channel name to remove.
        name: String,
    },
    /// 设置默认激活渠道
    Use {
        /// Channel name to persist as active.
        name: String,
    },
}

/// Subcommands under `qiuchenly rules`.
#[derive(Subcommand, Debug)]
pub(crate) enum RulesAction {
    /// 查看当前规则
    Show,
    /// 同步订阅规则
    Sync,
    /// 恢复内置规则
    Reset,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_invocation_defaults_to_none_command_and_auto_color() {
        let cli = Cli::try_parse_from(["qiuchenly"]).unwrap();
        assert!(cli.command.is_none());
        assert_eq!(cli.color, ColorChoice::Auto);
    }

    #[test]
    fn parses_tui_subcommand_and_flags() {
        let cli = Cli::try_parse_from([
            "qiuchenly",
            "tui",
            "--dry-run",
            "--yes",
            "--keep-download",
            "--appdir",
            "/tmp/Apps",
            "--channel",
            "mirror",
        ])
        .unwrap();
        let Some(Command::Tui(args)) = cli.command else {
            panic!("expected Tui subcommand");
        };
        assert!(args.dry_run);
        assert!(args.yes);
        assert!(args.keep_download);
        assert_eq!(args.appdir, PathBuf::from("/tmp/Apps"));
        assert_eq!(args.channel.channel.as_deref(), Some("mirror"));
    }

    #[test]
    fn parses_channel_use_and_global_color_flag() {
        let cli =
            Cli::try_parse_from(["qiuchenly", "--color", "never", "channel", "use", "mirror"])
                .unwrap();
        assert_eq!(cli.color, ColorChoice::Never);
        assert!(matches!(
            cli.command,
            Some(Command::Channel {
                action: ChannelAction::Use { name }
            }) if name == "mirror"
        ));

        let trailing_color =
            Cli::try_parse_from(["qiuchenly", "search", "raycast", "--color", "always"]).unwrap();
        assert_eq!(trailing_color.color, ColorChoice::Always);
        assert!(matches!(
            trailing_color.command,
            Some(Command::Search {
                channel: ChannelArgs { channel: None },
                ..
            })
        ));
    }
}
