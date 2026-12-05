use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;
use theolib_core::Home;

/// 신학 서재 로컬 MCP 서버 (stdio JSON-RPC 2.0).
/// 실행 파일 옆의 data 폴더(포터블) 또는 THEOLIB_HOME 경로의 서재 자료를 읽기 전용으로 제공한다.
#[derive(Parser)]
#[command(name = "theolib-mcp", version = theolib_core::mcp_server::SERVER_VERSION, about = "신학 서재 로컬 MCP 서버 (stdio)")]
struct Args {
    /// 자료 폴더 경로(생략 시 실행 파일 옆 data 폴더 또는 THEOLIB_HOME 사용)
    #[arg(long)]
    data: Option<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let home = match args.data {
        Some(p) => Home::at(p),
        None => Home::default_location()?,
    };
    theolib_core::mcp_server::serve_stdio(&home)
}
