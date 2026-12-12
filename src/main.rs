#![windows_subsystem = "windows"]

use windui::prelude::*;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

// 子进程窗口标志（GUI 程序 spawn 时默认不弹窗）
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// 内嵌 dwrite.dll（PE 缺此 dll 时释放到 exe 同目录）
#[derive(rust_embed::RustEmbed)]
#[folder = "res"]
struct Res;

// 内嵌资源的预期哈希（build.rs 生成）
include!(concat!(env!("OUT_DIR"), "/res_hashes.rs"));

static CFG_DIR: OnceLock<PathBuf> = OnceLock::new();
// 实际可写的日志文件（启动时探测确定）
static LOG_ACTUAL: OnceLock<PathBuf> = OnceLock::new();

const VERSION: &str = "1.1.0";

// 默认目标目录
const TARGET: &str = "X:\\TOOL";
const BATDIR: &str = "X:\\TOOL\\BAT";
const CMDDIR: &str = "X:\\TOOL\\CMD";
const WCSDIR: &str = "X:\\TOOL\\WCS";

const LOG_NAME: &str = "wzznz.log";
const REG_SUB: &str = "SOFTWARE\\WZZNZ\\Installed";

#[derive(Clone)]
struct OptItem {
    name: String,
    actions: Vec<(String, String, String)>, // (类型, 源相对路径, 目标)
    ok: bool,     // 源是否存在
    size_kb: u64, // 声明的占用大小（KB）
}

// 转换结果汇总
struct Outcome {
    total: usize,
    ok: usize,
    failed: Vec<String>,
    blocked: Option<String>,
}

fn main() {
    // 反调试：检测到调试器则警告并退出
    if is_debugged() {
        anti_debug_warn();
        std::process::exit(0xDEAD);
    }

    // 释放内嵌资源（dwrite.dll / PECMD.EXE / DrvIndex.exe / 7z）到 exe 同目录
    release_assets();

    // 完整性校验：释放的资源哈希须与内嵌记录一致，否则弹窗退出
    if !verify_assets() {
        tamper_warn();
        std::process::exit(0xBADC0DE);
    }

    let exe_dir = exe_dir_of();
    let _ = CFG_DIR.set(exe_dir.clone());
    // 初始化日志（同时确定日志真实落点）
    log(&format!("===== 外置转内置 v{} 启动 =====", VERSION));

    let args: Vec<String> = std::env::args().collect();

    // --reset：清除全部内置标记后退出
    if args.iter().any(|a| a == "--reset") {
        reset_cli();
        return;
    }

    // --auto / --auto=名称1,名称2：无界面转换
    if let Some(mode) = parse_auto(&args) {
        auto_run(mode);
        return;
    }

    // 读取配置
    let ini = exe_dir.join("外置转内置.ini");
    let (items, load_msg) = load_config(&ini, &exe_dir);

    // 每个选项一个 bool 信号
    let checks: Vec<Signal<bool>> = items.iter().map(|_| signal(false)).collect();
    let checks_for_list = checks.clone();
    let items_sig = signal(items.clone());
    let status = signal(load_msg);
    let progress = signal(0.0f32);
    let total_size = signal(String::from("已选 0 项 · 共 0 KB"));

    // 全选/反选/开始 按钮的闭包需要访问 checks
    let checks_select = checks.clone();
    let checks_invert = checks.clone();

    // 构建列表
    let items_for_rows = items_sig.clone();
    let checks_for_toggle = checks.clone();
    let total_for_toggle = total_size.clone();
    let items_for_toggle = items_sig.clone();
    let list = Element::list_signal(
        items_sig.clone(),
        |it: &OptItem| it.name.clone(),
        move |it: OptItem| {
            // 找到该行的索引对应的 check 信号
            let idx = items_for_rows
                .get()
                .iter()
                .position(|x| x.name == it.name)
                .unwrap_or(0);
            let chk = checks_for_list
                .get(idx)
                .cloned()
                .unwrap_or_else(|| signal(true));
            let ok_label = if it.ok { "可用" } else { "缺失" };
            let ok_role = if it.ok { Role::Success } else { Role::Danger };
            let inst = is_installed(&it.name);
            let inst_label = if inst { "已内置" } else { "未内置" };
            let inst_role = if inst { Role::Success } else { Role::TextMuted };
            let cks = checks_for_toggle.clone();
            let tot = total_for_toggle.clone();
            let its = items_for_toggle.clone();
            Element::row()
                .width_match()
                .height(34)
                .cross(Align::Center)
                .spacing(8)
                .child(
                    Element::checkbox(it.name.clone(), chk)
                        .weight(1.0)
                        .on_toggle({
                            let chk2 = chk.clone();
                            move |_| {
                                // 手动翻转（设了 on_toggle 会取代默认翻转）
                                chk2.set(!chk2.get());
                                // 重算勾选项总大小
                                recalc_total(&its, &cks, &tot);
                            }
                        }),
                )
                .child(
                    Element::label(ok_label)
                        .font_size(12.0)
                        .fg_role(ok_role)
                        .width(48),
                )
                .child(
                    Element::label(inst_label)
                        .font_size(12.0)
                        .fg_role(inst_role)
                        .width(56),
                )
                .child(
                    Element::label(if it.size_kb > 0 { format_size(it.size_kb) } else { String::new() })
                        .font_size(12.0)
                        .fg_role(Role::TextMuted)
                        .width(72),
                )
        },
    );

    let ui = Element::col()
        .fill()
        .bg(Color::hex(0xF5F6FA))
        .padding(16)
        .spacing(10)
        .child(
            Element::label("外置转内置 工具")
                .font_size(20.0)
                .fg(Color::hex(0x2C3E50))
                .height(28)
                .width_match(),
        )
        .child(
            Element::label("勾选要转为内置的模块")
                .font_size(12.0)
                .fg_role(Role::TextMuted)
                .height(18)
                .width_match(),
        )
        .child(list.weight(1.0).bg(Color::WHITE).corner(6.0))
        .child(Element::progress(progress.clone()).width_match())
        .child(
            Element::label(status.clone())
                .font_size(12.0)
                .fg_role(Role::TextMuted)
                .height(34)
                .max_lines(2)
                .width_match(),
        )
        .child(
            Element::label_signal(total_size.clone())
                .font_size(12.0)
                .fg_role(Role::TextMuted)
                .height(20)
                .max_lines(1)
                .truncate(Truncate::End)
                .width_match(),
        )
        .child(
            Element::label(format!("日志：{}", log_path_hint()))
                .font_size(11.0)
                .fg_role(Role::TextSubtle)
                .height(16)
                .max_lines(1)
                .truncate(Truncate::End)
                .width_match(),
        )
        .child(
            Element::row()
                .width_match()
                .height(38)
                .spacing(8)
                .child(Element::button("全选").on_click({
                    let cks = checks_select.clone();
                    let its = items_sig.clone();
                    let tot = total_size.clone();
                    move |_| {
                        for c in &cks {
                            c.set(true);
                        }
                        recalc_total(&its, &cks, &tot);
                    }
                }))
                .child(Element::button("反选").on_click({
                    let cks = checks_invert.clone();
                    let its = items_sig.clone();
                    let tot = total_size.clone();
                    move |_| {
                        for c in &cks {
                            c.set(!c.get());
                        }
                        recalc_total(&its, &cks, &tot);
                    }
                }))
                .child(Element::button("清除标记").on_click({
                    let items = items_sig.clone();
                    move |ctx| match clear_marks() {
                        Ok(n) => {
                            log(&format!("手动清除内置标记：{} 个", n));
                            // 重设列表数据以刷新"已内置"标记
                            let cur = items.get();
                            items.set(cur);
                            ctx.toast_ok(&format!("已清除 {} 个内置标记", n));
                        }
                        Err(e) => {
                            log(&format!("清除内置标记失败：{}", e));
                            ctx.toast_err(&format!("清除失败：{}", e));
                        }
                    }
                }))
                .child(Element::button("关于").on_click(|ctx| {
                    ctx.open_window(
                        Window::new("关于", 400, 320)
                            .resizable(false)
                            .centered(true)
                            .single("about")
                            .content(about_page),
                    );
                })),
        )
        .child(
            Element::row()
                .width_match()
                .height(38)
                .spacing(8)
                .child(
                    Element::button("开始转换")
                        .intent(Intent::Primary)
                        .weight(1.0)
                        .on_click({
                            let checks = checks.clone();
                            let items = items_sig.clone();
                            let status = status.clone();
                            let progress = progress.clone();
                            move |ctx| {
                                let sum = run_convert(&items.get(), &checks, &status, &progress);
                                // 重设列表数据以刷新"已内置"标记
                                let cur = items.get();
                                items.set(cur);
                                let msg = status.get();
                                if sum.failed.is_empty() && sum.blocked.is_none() {
                                    ctx.toast_ok(&msg);
                                } else {
                                    ctx.toast_err(&msg);
                                }
                            }
                        }),
                )
                .child(Element::button("退出").on_click(|_| std::process::exit(0))),
        );

    App::new("外置转内置", 460, 620)
        .bg(Color::hex(0xF5F6FA))
        .content(ui)
        .run();
}

// ============ 基础工具 ============

fn exe_dir_of() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// 给超长绝对路径加 \\?\ 前缀，并做词法归一（去掉 . 与 ..）
fn lp(p: &Path) -> PathBuf {
    let s = p.to_string_lossy().replace('/', "\\");
    if s.starts_with("\\\\?\\") || s.starts_with("\\\\.\\") {
        return PathBuf::from(s);
    }
    let abs = PathBuf::from(&s);
    let abs = if abs.is_absolute() {
        abs
    } else {
        match std::env::current_dir() {
            Ok(d) => d.join(abs),
            Err(_) => return PathBuf::from(s),
        }
    };
    // PE 里 X:\TOOL\... 一般不超 260，只有真实磁盘深路径才需要加前缀
    if abs.to_string_lossy().chars().count() < 240 {
        return abs;
    }
    let mut root = String::new();
    let mut parts: Vec<String> = Vec::new();
    for c in abs.components() {
        match c {
            Component::Prefix(pr) => root.push_str(&pr.as_os_str().to_string_lossy()),
            Component::RootDir => root.push('\\'),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            Component::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
        }
    }
    let joined = parts.join("\\");
    if let Some(rest) = root.strip_prefix("\\\\") {
        PathBuf::from(format!("\\\\?\\UNC\\{}{}", rest, joined))
    } else {
        PathBuf::from(format!("\\\\?\\{}{}", root, joined))
    }
}

fn fs_mkdir(p: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(lp(p))
}

fn fs_read_dir(p: &Path) -> std::io::Result<std::fs::ReadDir> {
    std::fs::read_dir(lp(p))
}

fn fs_read_all(p: &Path) -> std::io::Result<Vec<u8>> {
    std::fs::read(lp(p))
}

fn fs_write_all(p: &Path, data: &[u8]) -> std::io::Result<()> {
    std::fs::write(lp(p), data)
}

fn fs_exists(p: &Path) -> bool {
    std::fs::metadata(lp(p)).is_ok()
}

fn fs_is_dir(p: &Path) -> bool {
    std::fs::metadata(lp(p)).map(|m| m.is_dir()).unwrap_or(false)
}

// ============ 日志 ============

fn log_candidates() -> Vec<PathBuf> {
    let mut v = vec![PathBuf::from(TARGET).join(LOG_NAME)];
    v.push(exe_dir_of().join(LOG_NAME));
    v
}

fn timestamp() -> String {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

// 写一行日志：优先 X:\TOOL\wzznz.log，不可写则退回 exe 同目录
fn log(msg: &str) {
    let line = format!("[{}] {}\r\n", timestamp(), msg);
    for p in log_candidates() {
        if let Some(parent) = p.parent() {
            let _ = fs_mkdir(parent);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(lp(&p))
        {
            let empty = f.metadata().map(|m| m.len() == 0).unwrap_or(false);
            if empty {
                let _ = f.write_all(&[0xEF, 0xBB, 0xBF]);
            }
            if f.write_all(line.as_bytes()).is_ok() {
                let _ = LOG_ACTUAL.set(p);
                return;
            }
        }
    }
}

fn log_path_hint() -> String {
    if let Some(p) = LOG_ACTUAL.get() {
        return p.display().to_string();
    }
    log_candidates()
        .into_iter()
        .next()
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

// ============ 磁盘空间 ============

fn free_bytes(root: &str) -> Option<u64> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let h = HSTRING::from(root);
    let mut free: u64 = 0;
    unsafe {
        GetDiskFreeSpaceExW(&h, Some(&mut free), None, None).ok()?;
    }
    Some(free)
}

// 取路径所在盘符根（X:\）；UNC 或相对路径返回 None（不检查）
fn drive_root(p: &Path) -> Option<String> {
    let s = p.to_string_lossy();
    let b = s.as_bytes();
    if b.len() >= 2 && b[1] == b':' && (b[0] as char).is_ascii_alphabetic() {
        return Some(format!("{}:\\", (b[0] as char).to_ascii_uppercase()));
    }
    None
}

fn default_dir(typ: &str) -> &'static str {
    match typ {
        "软件" => TARGET,
        "bat" | "驱动" => BATDIR,
        "cmd" => CMDDIR,
        "wcs" => WCSDIR,
        _ => TARGET,
    }
}

// 第 4 字段（父目录）；空则用类型默认目录；相对路径相对 exe 目录
fn action_dst_dir(typ: &str, dst_override: &str, base: &Path) -> PathBuf {
    let d = dst_override.trim();
    if d.is_empty() {
        PathBuf::from(default_dir(typ))
    } else {
        let p = PathBuf::from(d);
        if p.is_absolute() {
            p
        } else {
            base.join(p)
        }
    }
}

// 转换前空间预检查：按声明的占用大小汇总到各目标盘，不足则中止
fn check_space(items: &[OptItem], selected: &[usize], base: &Path) -> Result<(), String> {
    use std::collections::BTreeMap;
    let mut need: BTreeMap<String, u64> = BTreeMap::new();
    for &i in selected {
        let it = &items[i];
        // 源本来就缺失的项不会占空间（转换时按失败处理），不参与预检查
        if it.size_kb == 0 || !it.ok {
            continue;
        }
        // 只有会落盘的动作用于判断所属磁盘
        let mut root = None;
        for (typ, _, dst) in &it.actions {
            if !matches!(typ.as_str(), "软件" | "bat" | "cmd" | "wcs") {
                continue;
            }
            root = drive_root(&action_dst_dir(typ, dst, base));
            if root.is_some() {
                break;
            }
        }
        if let Some(r) = root {
            *need.entry(r).or_insert(0) += it.size_kb.saturating_mul(1024);
        }
    }
    let mut errs: Vec<String> = Vec::new();
    for (root, bytes) in need {
        match free_bytes(&root) {
            Some(free) if bytes > free => errs.push(format!(
                "{} 需要 {}，可用 {}，缺 {}",
                root,
                format_size(bytes / 1024),
                format_size(free / 1024),
                format_size((bytes - free) / 1024)
            )),
            Some(_) => {}
            None => errs.push(format!("{} 不可用（盘符不存在或无法读取）", root)),
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join("；"))
    }
}

// ============ 释放内嵌资源 ============
fn release_assets() {
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        // 遍历内嵌资源，释放到 exe 同目录（保留子目录结构）
        for path in Res::iter() {
            let target = dir.join(path.as_ref());
            if fs_exists(&target) {
                continue;
            }
            if let Some(content) = Res::get(path.as_ref()) {
                if let Some(parent) = target.parent() {
                    let _ = fs_mkdir(parent);
                }
                let _ = fs_write_all(&target, content.data.as_ref());
            }
        }
    }
}

// ============ 读取配置 ============
// 支持双引号包裹的字段（字段内可含英文逗号，"" 表示一个引号）
fn split_fields(line: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' && cur.trim().is_empty() {
            cur.clear();
            quoted = true;
            in_quotes = true;
        } else if c == ',' {
            out.push(if quoted { cur.clone() } else { cur.trim().to_string() });
            cur.clear();
            quoted = false;
        } else {
            cur.push(c);
        }
    }
    out.push(if quoted { cur } else { cur.trim().to_string() });
    out
}

fn is_known_type(t: &str) -> bool {
    matches!(t, "软件" | "驱动" | "bat" | "cmd" | "wcs" | "CMD")
}

fn load_config(ini: &Path, base: &Path) -> (Vec<OptItem>, String) {
    if !fs_exists(ini) {
        return (Vec::new(), format!("未找到配置文件：{}", ini.display()));
    }
    let bytes = match fs_read_all(ini) {
        Ok(b) => b,
        Err(e) => return (Vec::new(), format!("读取失败：{}", e)),
    };
    let text = decode_auto(&bytes);
    let mut items: Vec<OptItem> = Vec::new();
    let mut bad_type = 0usize;
    let mut bad_line = 0usize;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        let parts = split_fields(line);
        if parts.len() < 3 {
            bad_line += 1;
            continue;
        }
        let typ = parts[0].clone();
        let src = parts[1].clone();
        let name = parts[2].clone();
        let dst = parts.get(3).cloned().unwrap_or_default();
        // 第 5 参数：占用大小（可空），如 50MB / 2GB / 800KB / 数字(KB)，仅软件/驱动计入
        let size_kb = if (typ == "软件" || typ == "驱动") && parts.len() >= 5 {
            parse_size_kb(&parts[4])
        } else {
            0
        };
        if name.is_empty() || src.is_empty() {
            bad_line += 1;
            continue;
        }
        if !is_known_type(&typ) {
            bad_type += 1;
        }
        let ok = if typ == "CMD" { true } else { fs_exists(&resolve(base, &src)) };
        if let Some(it) = items.iter_mut().find(|x| x.name == name) {
            it.actions.push((typ, src, dst));
            it.ok = it.ok && ok;
            it.size_kb += size_kb; // 累加（仅软件/驱动）
        } else {
            items.push(OptItem { name, actions: vec![(typ, src, dst)], ok, size_kb });
        }
    }
    let mut msg = format!("已加载 {} 个选项", items.len());
    if bad_type > 0 {
        msg.push_str(&format!("，{} 行类型无法识别", bad_type));
    }
    if bad_line > 0 {
        msg.push_str(&format!("，{} 行格式有误", bad_line));
    }
    (items, msg)
}

// 解析大小字符串为 KB：50MB→51200, 2GB→2097152, 800KB→800, 500→500(KB)
fn parse_size_kb(s: &str) -> u64 {
    let s = s.trim();
    if s.is_empty() {
        return 0;
    }
    let up = s.to_uppercase();
    if let Some(n) = up.strip_suffix("GB") {
        n.trim().parse::<f64>().map(|v| (v * 1024.0 * 1024.0) as u64).unwrap_or(0)
    } else if let Some(n) = up.strip_suffix("MB") {
        n.trim().parse::<f64>().map(|v| (v * 1024.0) as u64).unwrap_or(0)
    } else if let Some(n) = up.strip_suffix("KB") {
        n.trim().parse::<f64>().map(|v| v as u64).unwrap_or(0)
    } else {
        // 纯数字按 KB
        up.parse::<f64>().map(|v| v as u64).unwrap_or(0)
    }
}

// 格式化大小为易读字符串
fn format_size(kb: u64) -> String {
    if kb == 0 {
        "0 KB".to_string()
    } else if kb >= 1024 * 1024 {
        format!("{:.2} GB", kb as f64 / (1024.0 * 1024.0))
    } else if kb >= 1024 {
        format!("{:.2} MB", kb as f64 / 1024.0)
    } else {
        format!("{} KB", kb)
    }
}

// CMD 类型：统一交给 cmd /c 解析（start 的全部开关由 start 自己处理）
fn dispatch_cmd(cmdline: &str) -> Result<(), String> {
    let cmdline = cmdline.trim();
    if cmdline.is_empty() {
        return Err("命令行为空".into());
    }
    let lower = cmdline.to_lowercase();
    let is_start = lower == "start" || lower.starts_with("start ") || lower.starts_with("start\t");
    // start 自带 /min /max /wait 等开关；包装用的 cmd 窗口隐藏，避免闪一下黑框
    let flags = if is_start { CREATE_NO_WINDOW } else { CREATE_NEW_CONSOLE };
    // raw_arg：命令行原样交给 cmd，避免 Rust 的 \" 转义被 cmd 误解（start "" xxx 会失效）
    std::process::Command::new("cmd")
        .raw_arg("/c")
        .raw_arg(cmdline)
        .creation_flags(flags)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("执行失败：{}", e))
}

// "关于"独立窗口内容
fn about_page() -> Element {
    Element::col()
        .fill()
        .padding(24)
        .spacing(10)
        .cross(windui::spec::Align::Center)
        .child(Element::stack().size(72, 72).icon_bytes(include_bytes!("../assets/icon.ico")))
        .child(Element::label("外置转内置").font_size(22.0).font_weight(700))
        .child(Element::label(format!("版本 {}", VERSION)).font_size(13.0).fg_role(Role::TextMuted))
        .child(Element::label("作者：GotHCL458").font_size(13.0))
        .child(Element::label("将外置模块（软件/驱动/脚本/命令）转为内置").font_size(13.0).fg_role(Role::TextMuted))
        .child(Element::label("© 2026 GotHCL458").font_size(12.0).fg_role(Role::TextSubtle))
        .child(Element::flex_spacer())
        .child(Element::button("关闭").on_click(|ctx| ctx.request_close()))
}

// 简单 CRC32（与 build.rs 一致）
fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFFFFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB88320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

// 校验释放的资源：每个文件的 CRC32 须等于内嵌记录
fn verify_assets() -> bool {
    let dir = match std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        Some(d) => d,
        None => return true,
    };
    for (rel, expected) in RES_HASHES {
        let p = dir.join(rel);
        let bytes = match fs_read_all(&p) {
            Ok(b) => b,
            Err(_) => return false,
        };
        if crc32(&bytes) != *expected {
            return false;
        }
    }
    true
}

fn msg_box(text: &str, title: &str, error: bool) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK,
    };
    let text_w = HSTRING::from(text);
    let title_w = HSTRING::from(title);
    let icon = if error { MB_ICONERROR } else { MB_ICONINFORMATION };
    unsafe {
        MessageBoxW(None, &text_w, &title_w, MB_OK | icon);
    }
}

// 完整性校验失败提示
fn tamper_warn() {
    msg_box("程序完整性校验失败（资源被篡改），程序将退出。", "安全警告", true);
}

// 反调试检测：IsDebuggerPresent + CheckRemoteDebuggerPresent
fn is_debugged() -> bool {
    use windows::Win32::System::Diagnostics::Debug::{CheckRemoteDebuggerPresent, IsDebuggerPresent};
    use windows::Win32::Foundation::*;
    unsafe {
        if IsDebuggerPresent().as_bool() {
            return true;
        }
        let mut present = BOOL(0);
        let me = windows::Win32::System::Threading::GetCurrentProcess();
        let _ = CheckRemoteDebuggerPresent(me, &mut present);
        present.as_bool()
    }
}

// 检测到调试器时的警告
fn anti_debug_warn() {
    msg_box("检测到调试器，程序将退出。", "安全警告", true);
}

// 读取某选项是否已内置（HKLM\SOFTWARE\WZZNZ\Installed\<name> 存在则为真）
fn is_installed(name: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::*;
    unsafe {
        let mut hkey = HKEY::default();
        let sub = wide(REG_SUB);
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(sub.as_ptr()), 0, KEY_READ, &mut hkey) != ERROR_SUCCESS {
            return false;
        }
        let name_w = wide(name);
        let mut ty = REG_NONE;
        let r = RegQueryValueExW(hkey, PCWSTR(name_w.as_ptr()), None, Some(&mut ty), None, None);
        let _ = RegCloseKey(hkey);
        r == ERROR_SUCCESS
    }
}

// 标记某选项为已内置（仅在整项全部动作成功后调用）
fn mark_installed(name: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::*;
    unsafe {
        let sub = wide(REG_SUB);
        let mut hkey = HKEY::default();
        if RegCreateKeyW(HKEY_LOCAL_MACHINE, PCWSTR(sub.as_ptr()), &mut hkey) != ERROR_SUCCESS {
            return false;
        }
        let name_w = wide(name);
        let data: u32 = 1;
        let r = RegSetValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            0,
            REG_DWORD,
            Some(&data.to_le_bytes()),
        );
        let _ = RegCloseKey(hkey);
        r == ERROR_SUCCESS
    }
}

// 命令行模式下附到父进程控制台，让 println 能看到输出
fn attach_console() {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

// 清除全部内置标记，返回清除个数
fn clear_marks() -> Result<usize, String> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::*;
    unsafe {
        let sub = wide(REG_SUB);
        let mut hkey = HKEY::default();
        let rc = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sub.as_ptr()),
            0,
            KEY_READ | KEY_WRITE,
            &mut hkey,
        );
        if rc == ERROR_FILE_NOT_FOUND {
            // 键不存在，视为已经是空
            return Ok(0);
        }
        if rc != ERROR_SUCCESS {
            return Err(format!("打开注册表失败（错误码 {}）", rc.0));
        }
        // 先枚举值名，再逐个删除（避免边删边枚举）
        let mut names: Vec<Vec<u16>> = Vec::new();
        let mut idx = 0u32;
        loop {
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            if RegEnumValueW(hkey, idx, PWSTR(buf.as_mut_ptr()), &mut len, None, None, None, None)
                != ERROR_SUCCESS
            {
                break;
            }
            buf.truncate(len as usize);
            names.push(buf);
            idx += 1;
        }
        let all = names.len();
        let mut removed = 0usize;
        for n in names {
            let mut z = n.clone();
            z.push(0);
            if RegDeleteValueW(hkey, PCWSTR(z.as_ptr())) == ERROR_SUCCESS {
                removed += 1;
            }
        }
        let _ = RegCloseKey(hkey);
        if removed < all {
            return Err(format!("仅清除 {}/{} 个（需管理员权限）", removed, all));
        }
        Ok(removed)
    }
}

// --reset 命令行：清除标记后输出结果（不弹窗，避免自动化卡住）
fn reset_cli() {
    attach_console();
    match clear_marks() {
        Ok(n) => {
            log(&format!("[reset] 已清除 {} 个内置标记", n));
            println!("[reset] 已清除 {} 个内置标记", n);
            std::process::exit(0);
        }
        Err(e) => {
            log(&format!("[reset] 清除失败：{}", e));
            eprintln!("[reset] 清除失败：{}", e);
            std::process::exit(1);
        }
    }
}

// 检测文本编码：返回 (是否UTF8, 是否有BOM)
fn detect_encoding(bytes: &[u8]) -> (bool, bool) {
    // UTF-8 BOM
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return (true, true);
    }
    // UTF-16 BOM → 不处理（罕见）
    // 尝试 UTF-8 解码
    if std::str::from_utf8(bytes).is_ok() {
        return (true, false);
    }
    // 回退 GBK
    (false, false)
}

// 确保 wcs 首行有 #code 编码声明（UTF-8→65001，GBK→936），不改变原编码
fn inject_wcs_code(path: &Path) -> std::io::Result<()> {
    let bytes = fs_read_all(path)?;
    let (is_utf8, _) = detect_encoding(&bytes);
    // 若已有 #code 声明则不处理
    let head_text = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]);
    if head_text.contains("#code=") {
        return Ok(());
    }
    let code_line: &str = if is_utf8 { "#code=65001\r\n" } else { "#code=936\r\n" };
    let mut out = Vec::with_capacity(bytes.len() + code_line.len() + 3);
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        // 有 BOM：BOM + code 声明 + 原内容
        out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        out.extend_from_slice(code_line.as_bytes());
        out.extend_from_slice(&bytes[3..]);
    } else {
        out.extend_from_slice(code_line.as_bytes());
        out.extend_from_slice(&bytes);
    }
    fs_write_all(path, &out)
}

// 重算勾选项总大小并更新显示（顺带对比 X: 可用空间）
fn recalc_total(items: &Signal<Vec<OptItem>>, checks: &[Signal<bool>], total: &Signal<String>) {
    let data = items.get();
    let mut sum: u64 = 0;
    let mut cnt = 0;
    for (i, item) in data.iter().enumerate() {
        if checks.get(i).map(|c| c.get()).unwrap_or(false) {
            sum += item.size_kb;
            cnt += 1;
        }
    }
    let mut line = format!("已选 {} 项 · 共 {}", cnt, format_size(sum));
    if sum > 0 {
        if let Some(free) = free_bytes("X:\\") {
            line.push_str(&format!(" · X: 可用 {}", format_size(free / 1024)));
            if sum.saturating_mul(1024) > free {
                line.push_str("（空间不足）");
            }
        }
    }
    total.set(line);
}

// 把 bat/cmd 副本转为 GBK 编码，并在首行插入 @chcp 936（确保 cmd 用 GBK 读）
fn inject_chcp(path: &Path) -> std::io::Result<()> {
    let bytes = fs_read_all(path)?;
    let (is_utf8, _) = detect_encoding(&bytes);
    // 解码为字符串（去 BOM）
    let s = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) { &bytes[3..] } else { &bytes[..] };
    let text = if is_utf8 {
        match std::str::from_utf8(s) {
            Ok(t) => t.to_string(),
            Err(_) => {
                let (t, _, _) = encoding_rs::GBK.decode(&bytes);
                t.into_owned()
            }
        }
    } else {
        let (t, _, _) = encoding_rs::GBK.decode(&bytes);
        t.into_owned()
    };
    // 首行插入 @chcp 936（若未插入过）
    let with_chcp = if text.trim_start().to_lowercase().starts_with("@chcp") {
        text
    } else {
        format!("@chcp 936 >nul\r\n{}", text)
    };
    // 统一换行为 CRLF（Windows bat/cmd 必须 CRLF，否则 @echo off 失效）
    let normalized = with_chcp.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
    // 统一 GBK 编码保存
    let (gbk, _, _) = encoding_rs::GBK.encode(&normalized);
    fs_write_all(path, &gbk)
}

// 带重试的拷贝/解压：失败等 500ms 重试，最多 3 次
fn copy_with_retry(src: &Path, dst_dir: &Path) -> Result<(), String> {
    let mut last_err = String::new();
    for attempt in 1..=3 {
        match copy_or_extract(src, dst_dir) {
            Ok(_) => return Ok(()),
            Err(e) => {
                last_err = e.to_string();
                if attempt < 3 {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            }
        }
    }
    Err(last_err)
}

fn copy_or_extract(src: &Path, dst_dir: &Path) -> std::io::Result<()> {
    if fs_is_dir(src) {
        let bn = src.file_name().unwrap_or_default();
        copy_dir(src, &dst_dir.join(bn))
    } else {
        let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        match ext.as_str() {
            "zip" => {
                let bn = src.file_stem().unwrap_or_default();
                extract_zip(src, &dst_dir.join(bn))
            }
            "7z" => {
                let bn = src.file_stem().unwrap_or_default();
                let target = dst_dir.join(bn);
                fs_mkdir(&target)?;
                sevenz_rust::decompress_file(lp(src), lp(&target))
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
            }
            _ => std::fs::copy(lp(src), lp(&dst_dir.join(src.file_name().unwrap_or_default()))).map(|_| ()),
        }
    }
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs_mkdir(dst)?;
    for e in fs_read_dir(src)? {
        let e = e?;
        let p = e.path();
        let t = dst.join(e.file_name());
        if fs_is_dir(&p) {
            copy_dir(&p, &t)?;
        } else {
            std::fs::copy(lp(&p), lp(&t))?;
        }
    }
    Ok(())
}

fn extract_zip(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs_mkdir(dst)?;
    let f = std::fs::File::open(lp(src))?;
    let mut a = zip::ZipArchive::new(f)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
    a.extract(lp(dst))
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
}

fn install_driver(inf: &Path) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::Devices::DeviceAndDriverInstallation::{DiInstallDriverW, DIINSTALLDRIVER_FLAGS};
    let p = HSTRING::from(inf.as_os_str());
    let mut reboot = windows::Win32::Foundation::BOOL(0);
    unsafe {
        DiInstallDriverW(None, &p, DIINSTALLDRIVER_FLAGS(0), Some(&mut reboot))
            .map_err(|e| format!("DiInstallDriverW 失败：{}", e))?;
    }
    if reboot.as_bool() {
        log(&format!("  提示：{} 安装后需要重启", inf.display()));
    }
    Ok(())
}

fn resolve(base: &Path, rel: &str) -> PathBuf {
    let p = PathBuf::from(rel.trim());
    if p.is_absolute() { p } else { base.join(p) }
}

fn decode_auto(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        let (s, _, _) = encoding_rs::UTF_8.decode(&bytes[3..]);
        return s.into_owned();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let (s, _, _) = encoding_rs::GBK.decode(bytes);
    s.into_owned()
}

fn pecmd_path() -> PathBuf {
    if let Some(dir) = CFG_DIR.get() {
        let p = dir.join("PECMD.EXE");
        if fs_exists(&p) {
            return p;
        }
    }
    PathBuf::from("PECMD.EXE")
}

fn drvindex_path() -> PathBuf {
    if let Some(dir) = CFG_DIR.get() {
        let p = dir.join("DrvIndex.exe");
        if fs_exists(&p) {
            return p;
        }
    }
    PathBuf::from("DrvIndex.exe")
}

// 执行单个动作；Err 表示该动作明确失败（上层因此不写"已内置"标记）
fn run_action(typ: &str, rel: &str, dst: &str, base: &Path) -> Result<(), String> {
    if typ == "CMD" {
        return dispatch_cmd(rel);
    }
    if !is_known_type(typ) {
        return Err(format!("未知类型「{}」", typ));
    }
    let full = resolve(base, rel);
    if !fs_exists(&full) {
        return Err(format!("源不存在：{}", full.display()));
    }
    dispatch(typ, &full, dst, base)
}

fn dispatch(typ: &str, full: &Path, dst_override: &str, base: &Path) -> Result<(), String> {
    let dst_dir = action_dst_dir(typ, dst_override, base);
    fs_mkdir(&dst_dir).map_err(|e| format!("创建目录失败 {}：{}", dst_dir.display(), e))?;

    match typ {
        "软件" => copy_with_retry(full, &dst_dir),
        "驱动" => {
            let ext = full.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if ext == "inf" {
                install_driver(full)
            } else {
                let drv = drvindex_path();
                std::process::Command::new(&drv)
                    .arg("-b")
                    .arg(full)
                    .arg("-hide")
                    .current_dir(CFG_DIR.get().map(|p| p.as_path()).unwrap_or(Path::new(".")))
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| format!("启动 DrvIndex 失败（{}）：{}", drv.display(), e))
            }
        }
        "wcs" => {
            copy_with_retry(full, &dst_dir)?;
            let d = dst_dir.join(full.file_name().unwrap_or_default());
            // 确保 wcs 首行有 #code 编码声明（否则 PECMD 按默认编码读会乱码）
            inject_wcs_code(&d).map_err(|e| format!("写入失败 {}：{}", d.display(), e))?;
            let pecmd = pecmd_path();
            std::process::Command::new(&pecmd)
                .arg("LOAD")
                .arg(&d)
                .creation_flags(CREATE_NEW_CONSOLE)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("启动 PECMD 失败（{}）：{}", pecmd.display(), e))
        }
        "bat" | "cmd" => {
            copy_with_retry(full, &dst_dir)?;
            let d = dst_dir.join(full.file_name().unwrap_or_default());
            inject_chcp(&d).map_err(|e| format!("写入失败 {}：{}", d.display(), e))?;
            std::process::Command::new("cmd")
                .arg("/c")
                .arg(&d)
                .creation_flags(CREATE_NEW_CONSOLE)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("执行失败 {}：{}", d.display(), e))
        }
        other => Err(format!("未知类型「{}」", other)),
    }
}

fn run_convert(
    items: &[OptItem],
    checks: &[Signal<bool>],
    status: &Signal<String>,
    progress: &Signal<f32>,
) -> Outcome {
    let base = CFG_DIR.get().cloned().unwrap_or_else(|| PathBuf::from("."));
    let selected: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(i, _)| checks.get(*i).map(|c| c.get()).unwrap_or(false))
        .map(|(i, _)| i)
        .collect();
    if selected.is_empty() {
        status.set("未勾选任何选项".into());
        return Outcome { total: 0, ok: 0, failed: Vec::new(), blocked: None };
    }
    let total = selected.len();

    // 空间预检查：不够就中止，而不是复制到一半失败
    if let Err(e) = check_space(items, &selected, &base) {
        let msg = format!("空间不足，已中止：{}", e);
        status.set(msg.clone());
        log(&msg);
        return Outcome { total, ok: 0, failed: Vec::new(), blocked: Some(msg) };
    }

    log(&format!("===== 开始转换：{} 项 =====", total));
    let mut ok = 0usize;
    let mut failed: Vec<String> = Vec::new();

    for (n, &idx) in selected.iter().enumerate() {
        let it = &items[idx];
        status.set(format!("正在处理：{}（{}/{}）", it.name, n + 1, total));
        progress.set((n as f32) / (total as f32));
        log(&format!("[{}] 开始，{} 个动作", it.name, it.actions.len()));

        let mut errs: Vec<String> = Vec::new();
        for (typ, rel, dst) in &it.actions {
            let target = if typ == "CMD" {
                "（直接执行，不落文件）".to_string()
            } else if dst.trim().is_empty() {
                action_dst_dir(typ, "", &base).display().to_string()
            } else {
                dst.clone()
            };
            match run_action(typ, rel, dst, &base) {
                Ok(()) => log(&format!("  成功：{} | 源={} | 目标={}", typ, rel, target)),
                Err(e) => {
                    log(&format!("  失败：{} | 源={} | 目标={} | 错误={}", typ, rel, target, e));
                    errs.push(e);
                }
            }
        }

        if errs.is_empty() {
            if mark_installed(&it.name) {
                log(&format!("[{}] 全部动作成功，已写入内置标记", it.name));
            } else {
                log(&format!("[{}] 全部动作成功，但写入内置标记失败（需管理员权限）", it.name));
            }
            ok += 1;
        } else {
            log(&format!(
                "[{}] {} 个动作失败，不写入内置标记：{}",
                it.name,
                errs.len(),
                errs.join(" | ")
            ));
            failed.push(it.name.clone());
        }
    }

    progress.set(1.0);
    let msg = if failed.is_empty() {
        format!("完成：{} 项全部成功（日志：{}）", ok, log_path_hint())
    } else {
        format!(
            "完成：{} 项成功，{} 项失败：{}（日志：{}）",
            ok,
            failed.len(),
            failed.join("、"),
            log_path_hint()
        )
    };
    status.set(msg.clone());
    log(&msg);
    Outcome { total, ok, failed, blocked: None }
}

enum AutoMode {
    All,
    Only(Vec<String>),
}

// --auto → 全部；--auto=名称1,名称2 → 只转换指定项
fn parse_auto(args: &[String]) -> Option<AutoMode> {
    for a in args {
        if a == "--auto" {
            return Some(AutoMode::All);
        }
        if let Some(rest) = a.strip_prefix("--auto=") {
            let names: Vec<String> = rest
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if names.is_empty() {
                return Some(AutoMode::All);
            }
            return Some(AutoMode::Only(names));
        }
    }
    None
}

fn auto_run(mode: AutoMode) {
    attach_console();
    let exe_dir = exe_dir_of();
    let ini = exe_dir.join("外置转内置.ini");
    let (items, msg) = load_config(&ini, &exe_dir);
    println!("[auto] {}", msg);
    log(&format!("[auto] {}", msg));
    if items.is_empty() {
        eprintln!("[auto] 无可转换项，退出");
        log("[auto] 无可转换项，退出");
        std::process::exit(2);
    }

    let checks: Vec<Signal<bool>> = match &mode {
        AutoMode::All => items.iter().map(|_| signal(true)).collect(),
        AutoMode::Only(names) => {
            let mut missing: Vec<String> = Vec::new();
            for n in names {
                if !items.iter().any(|it| &it.name == n) {
                    missing.push(n.clone());
                }
            }
            if !missing.is_empty() {
                let m = format!("[auto] 找不到这些选项：{}", missing.join("、"));
                println!("{}", m);
                log(&m);
            }
            items.iter().map(|it| signal(names.contains(&it.name))).collect()
        }
    };

    if !checks.iter().any(|c| c.get()) {
        eprintln!("[auto] 没有匹配到任何选项，退出");
        log("[auto] 没有匹配到任何选项，退出");
        std::process::exit(2);
    }

    let status = signal(String::new());
    let progress = signal(0.0f32);
    let sum = run_convert(&items, &checks, &status, &progress);
    println!("[auto] {}", status.get());
    println!("[auto] 共 {} 项，成功 {} 项，失败 {} 项", sum.total, sum.ok, sum.failed.len());
    let code = if sum.blocked.is_some() {
        3
    } else if sum.failed.is_empty() {
        0
    } else {
        1
    };
    std::process::exit(code);
}
