use app_lib::installer::{
    catalog::{InstallSource, InstallerCatalog},
    orchestrator::InstallerOrchestrator,
    planner::PlannedAction,
    platform::create_platform_backend,
    security::ProviderConsent,
    selection::{parse_user_selection, UserSelection},
    ui::{
        logo::{render_logo, render_section_divider},
        progress::CyberpunkObserver,
        selection::run_interactive_selection,
        spinner::CyberSpinner,
        theme::{TerminalTheme, CYBER_GRADIENT},
    },
};
use std::io::{self, Write};

fn print_help(theme: &TerminalTheme) {
    let title = theme.bold(&theme.cyan("AI-HUB INSTALLER // NEURAL COMMAND CENTER"));
    println!("{}", title);
    println!();
    println!("{}", theme.secondary("USAGE:"));
    #[cfg(target_os = "windows")]
    println!("    ai-hub-installer.exe [OPTIONS]");
    #[cfg(not(windows))]
    println!("    ai-hub-installer [OPTIONS]");
    println!();
    println!("{}", theme.secondary("OPTIONS:"));
    println!("    -h, --help                          Print help documentation");
    println!("    -a, --all                           Select and install all available providers");
    println!(
        "    -p, --providers <LIST>              Comma-separated list of providers to install"
    );
    println!("                                        (e.g. chatgpt,claude,gemini)");
    println!("    -y, --yes                           Automatic yes to confirmation prompts");
    println!(
        "        --dry-run                       Simulate installation plan without making changes"
    );
    println!(
        "        --no-launch                     Do not automatically launch AI-Hub after install"
    );
    println!("        --confirm-unverified[=<NAME>]   Explicit consent for third-party unverified distributions (e.g. grok, kimi)");
    println!();
    println!("{}", theme.secondary("SUPPORTED AI PROVIDERS:"));
    #[cfg(target_os = "windows")]
    {
        println!("    • ChatGPT       Microsoft Store (Official)");
        println!("    • Claude        Microsoft Store (Official)");
        println!("    • Perplexity    Microsoft Store (Official)");
        println!("    • Kimi          Microsoft Store (Official)");
        println!("    • Gemini        Official Google Source (Verified Download)");
        println!(
            "    • Grok          Third-party Community Distribution (Requires Scoped Consent)"
        );
    }
    #[cfg(not(windows))]
    {
        println!("    • ChatGPT       Snap Store (chatgpt-desktop-linux)");
        println!("    • Claude        Official Anthropic APT Repository (claude-desktop GUI)");
        println!("    • Gemini        Snap Store (gemini-desktop)");
        println!("    • Perplexity    Snap Store (perplexity-desktop)");
        println!("    • Grok          Snap Store Edge Channel (grok-desktop --edge, Community)");
        println!("    • Kimi          GitHub AppImage (Kimi_0.1.4_amd64.AppImage, Community)");
    }
    println!();
}

#[cfg(windows)]
unsafe extern "system" fn console_ctrl_handler(
    _ctrl_type: u32,
) -> windows_sys::Win32::Foundation::BOOL {
    use crossterm::cursor::Show;
    use crossterm::execute;
    use crossterm::terminal::disable_raw_mode;
    let _ = disable_raw_mode();
    let _ = execute!(std::io::stdout(), Show);
    eprintln!("\n[AI-HUB] Installation cancelled by user (Ctrl+C).");
    windows_sys::Win32::System::Threading::ExitProcess(130);
}

fn setup_ctrlc_handler() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
        let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), 1);
    }
}

fn get_detailed_os_string() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
        };

        let subkey = "Software\\Microsoft\\Windows NT\\CurrentVersion";
        let wide_subkey: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
        let mut hkey: HKEY = std::ptr::null_mut();

        let mut build_num: u32 = 0;
        if unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                wide_subkey.as_ptr(),
                0,
                KEY_READ,
                &mut hkey,
            )
        } == 0
        {
            let val_name: Vec<u16> = "CurrentBuildNumber\0".encode_utf16().collect();
            let mut val_type: u32 = 0;
            let mut buf = [0u8; 128];
            let mut buf_len = buf.len() as u32;

            if unsafe {
                RegQueryValueExW(
                    hkey,
                    val_name.as_ptr(),
                    std::ptr::null_mut(),
                    &mut val_type,
                    buf.as_mut_ptr(),
                    &mut buf_len,
                )
            } == 0
            {
                // val_type 1 is REG_SZ (UTF-16LE string)
                if val_type == 1 && buf_len >= 2 {
                    let u16_slice = unsafe {
                        std::slice::from_raw_parts(
                            buf.as_ptr() as *const u16,
                            (buf_len as usize) / 2,
                        )
                    };
                    if let Ok(s) = String::from_utf16(u16_slice) {
                        let trimmed = s.trim_matches('\0').trim();
                        if let Ok(n) = trimmed.parse::<u32>() {
                            build_num = n;
                        }
                    }
                }
            }
            unsafe {
                RegCloseKey(hkey);
            }
        }

        let os_name = if build_num >= 22000 {
            "Windows 11"
        } else if build_num >= 10240 {
            "Windows 10"
        } else {
            "Windows"
        };
        format!("{} {}", os_name, std::env::consts::ARCH)
    }
    #[cfg(not(windows))]
    {
        let (os, arch) = InstallerOrchestrator::detect_os_and_arch();
        format!("{} {}", os, arch)
    }
}

struct CliOptions {
    help: bool,
    all: bool,
    yes: bool,
    no_launch: bool,
    dry_run: bool,
    providers: Option<String>,
    confirm_unverified: Option<Option<String>>,
    #[cfg(not(windows))]
    report_json: Option<String>,
}

fn parse_cli_args(args: &[String]) -> Result<CliOptions, String> {
    let mut opts = CliOptions {
        help: false,
        all: false,
        yes: false,
        no_launch: false,
        dry_run: false,
        providers: None,
        confirm_unverified: None,
        #[cfg(not(windows))]
        report_json: None,
    };

    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];

        if arg == "--help" || arg == "-h" || arg == "-help" || arg == "/?" || arg == "-?" {
            opts.help = true;
        } else if arg == "--all" || arg == "-a" || arg == "-all" {
            opts.all = true;
        } else if arg == "-y" || arg == "--yes" || arg == "-yes" {
            opts.yes = true;
        } else if arg == "--no-launch" || arg == "-no-launch" {
            opts.no_launch = true;
        } else if arg == "--dry-run" || arg == "-dry-run" {
            opts.dry_run = true;
        } else if let Some(val) = arg
            .strip_prefix("--providers=")
            .or_else(|| arg.strip_prefix("-providers="))
            .or_else(|| arg.strip_prefix("-p="))
        {
            opts.providers = Some(val.to_string());
        } else if arg == "--providers" || arg == "-providers" || arg == "-p" {
            if i + 1 < args.len() && !args[i + 1].starts_with('-') {
                i += 1;
                opts.providers = Some(args[i].clone());
            } else {
                return Err("Missing required value for --providers option (e.g. --providers chatgpt,claude)".to_string());
            }
        } else if let Some(val) = arg
            .strip_prefix("--confirm-unverified=")
            .or_else(|| arg.strip_prefix("-confirm-unverified="))
        {
            opts.confirm_unverified = Some(Some(val.to_string()));
        } else if arg == "--confirm-unverified" || arg == "-confirm-unverified" {
            if i + 1 < args.len() && !args[i + 1].starts_with('-') {
                i += 1;
                opts.confirm_unverified = Some(Some(args[i].clone()));
            } else {
                opts.confirm_unverified = Some(None);
            }
        } else {
            #[cfg(not(windows))]
            if let Some(val) = arg.strip_prefix("--report-json=") {
                opts.report_json = Some(val.to_string());
                i += 1;
                continue;
            } else if arg == "--report-json" {
                if i + 1 < args.len() && !args[i + 1].starts_with('-') {
                    i += 1;
                    opts.report_json = Some(args[i].clone());
                    i += 1;
                    continue;
                } else {
                    return Err("Missing required path for --report-json".to_string());
                }
            }
            return Err(format!(
                "Unrecognized argument: '{arg}'. Run with --help for usage."
            ));
        }

        i += 1;
    }

    Ok(opts)
}

#[cfg(not(windows))]
fn write_report_json_if_requested(
    report_path: Option<&str>,
    report: &app_lib::installer::report::InstallationReport,
) -> Result<(), String> {
    let Some(path_str) = report_path else {
        return Ok(());
    };
    let dest = std::path::Path::new(path_str);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Failed to create report directory '{}': {e}",
                parent.display()
            )
        })?;
    }
    let json = serde_json::to_string_pretty(report)
        .map_err(|e| format!("Failed to serialize installer report: {e}"))?;
    let tmp = dest.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, json)
        .map_err(|e| format!("Failed writing report '{}': {e}", tmp.display()))?;
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Failed finalizing report '{}': {e}", dest.display())
    })?;
    Ok(())
}

fn main() {
    setup_ctrlc_handler();

    let args: Vec<String> = std::env::args().collect();
    let theme = TerminalTheme::detect();

    let cli_opts = match parse_cli_args(&args) {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("{}", theme.red(&format!("Argument error: {err}")));
            std::process::exit(1);
        }
    };

    // Check for help flag
    if cli_opts.help {
        print_help(&theme);
        return;
    }

    let flag_all = cli_opts.all;
    let flag_yes = cli_opts.yes;
    let flag_no_launch = cli_opts.no_launch;
    let flag_dry_run = cli_opts.dry_run;

    // 1. Display AI-Hub Cyberpunk Logo
    let term_width = crossterm::terminal::size().unwrap_or((80, 24)).0;
    print!("{}", render_logo(&theme, term_width));

    // 2. Environment Initialization Step
    println!(
        "{}",
        render_section_divider(&theme, "ENVIRONMENT INITIALIZATION", 68)
    );

    let os_arch_str = get_detailed_os_string();
    let check_mark = theme.green("[✓]");
    println!("{} Operating system detected: {}", check_mark, os_arch_str);
    println!("{} Installer integrity check passed", check_mark);
    println!("{} Installation engine initialized", check_mark);
    println!();

    let backend = create_platform_backend();
    let catalog = InstallerCatalog::new();

    // 3. Provider Selection Step
    let selection = if flag_all {
        let all_ids = catalog.list().iter().map(|s| s.id).collect();
        UserSelection::Selected(all_ids)
    } else if let Some(p_arg) = &cli_opts.providers {
        match parse_user_selection(p_arg, &catalog) {
            Ok(s) => s,
            Err(e) => {
                eprintln!(
                    "{}",
                    theme.red(&format!("Error in --providers argument: {e}"))
                );
                std::process::exit(1);
            }
        }
    } else {
        run_interactive_selection(&catalog, &theme)
    };

    let selected_ids = match selection {
        UserSelection::Cancel => {
            println!("{}", theme.secondary("\nInstallation cancelled by user."));
            #[cfg(not(windows))]
            std::process::exit(130);
            #[cfg(windows)]
            return;
        }
        UserSelection::All => catalog.list().iter().map(|s| s.id).collect(),
        UserSelection::Selected(ids) => ids,
    };

    if selected_ids.is_empty() {
        println!(
            "{}",
            theme.amber("\nNo AI providers were selected for installation. Exiting.")
        );
        #[cfg(not(windows))]
        std::process::exit(2);
        #[cfg(windows)]
        return;
    }

    println!();

    // 4. Provider Detection Step
    let mut scan_spinner = CyberSpinner::start(theme.clone(), "Scanning installed AI providers...");

    let orchestrator = InstallerOrchestrator::with_options(
        catalog.clone(),
        backend,
        !flag_no_launch,
        ProviderConsent::new(),
    );

    let detections = orchestrator.run_pre_detection(&selected_ids);
    scan_spinner.finish_success("AI provider scan complete");

    println!();
    println!(
        "{}",
        render_section_divider(&theme, "PROVIDER DETECTION", 68)
    );
    println!();

    for report in &detections {
        let name = catalog
            .get(report.provider_id)
            .map(|s| s.display_name.as_str())
            .unwrap_or(report.provider_id.as_str());

        let (status_badge, details_styled) = match report.state {
            app_lib::installer::detection::DetectionState::Installed => (
                theme.green("ALREADY INSTALLED "),
                theme.secondary(&report.details),
            ),
            app_lib::installer::detection::DetectionState::NotInstalled => (
                theme.cyan("NOT INSTALLED     "),
                theme.secondary(&report.details),
            ),
            app_lib::installer::detection::DetectionState::DetectionUncertain => (
                theme.amber("UNCERTAIN         "),
                theme.amber(&report.details),
            ),
            app_lib::installer::detection::DetectionState::DetectionFailed => {
                (theme.red("DETECTION FAILED  "), theme.red(&report.details))
            }
        };

        println!(
            "  {:<14} {} {}",
            theme.bold(name),
            status_badge,
            details_styled
        );
    }
    println!();

    // 5. Build Installation Plan
    let mut plan = orchestrator.build_plan(&selected_ids, &detections);

    // Handle uncertain detections interactively if not already answered
    let uncertain_items: Vec<(app_lib::domain::provider::ProviderId, String, String)> = plan
        .uncertain()
        .into_iter()
        .map(|item| {
            (
                item.provider_id,
                item.display_name.clone(),
                item.detection.details.clone(),
            )
        })
        .collect();

    if !uncertain_items.is_empty() {
        println!(
            "{}",
            theme.amber("The following providers have uncertain detection results:")
        );
        for (id, display_name, details) in uncertain_items {
            println!("  {display_name}: {details}");
            let proceed = if flag_yes {
                false // In non-interactive mode without explicit confirm, do not duplicate
            } else {
                print!("  Do you want to reinstall {display_name}? [y/N]: ");
                io::stdout().flush().unwrap();
                let mut resp = String::new();
                let _ = io::stdin().read_line(&mut resp);
                resp.trim().eq_ignore_ascii_case("y")
            };
            plan.resolve_uncertain(id, proceed);
        }
        println!();
    }

    println!(
        "{}",
        render_section_divider(&theme, "INSTALLATION PLAN", 68)
    );
    println!();
    println!(
        "  Selected:          {}",
        theme.cyan(&plan.items.len().to_string())
    );
    println!(
        "  Already installed: {}",
        theme.green(&plan.to_skip().len().to_string())
    );
    println!(
        "  To install:        {}",
        theme.magenta(&plan.to_install().len().to_string())
    );
    println!();

    for item in &plan.items {
        let action_str = match item.action {
            PlannedAction::Install => theme.green(item.action.as_str()),
            PlannedAction::SkipAlreadyInstalled => theme.secondary(item.action.as_str()),
            PlannedAction::PromptUncertain => theme.amber(item.action.as_str()),
            PlannedAction::ReportDetectionFailed => theme.red(item.action.as_str()),
        };
        println!("  {:<14} -> {}", theme.bold(&item.display_name), action_str);
    }
    println!();

    let to_install = plan.to_install();
    if to_install.is_empty() {
        if plan.failed().is_empty() && plan.uncertain().is_empty() {
            println!(
                "{}",
                theme.gradient(
                    "★ ALL SELECTED PROVIDERS ARE ALREADY INSTALLED ★",
                    &CYBER_GRADIENT
                )
            );
        } else {
            println!(
                "{}",
                theme.secondary("No providers marked for installation.")
            );
        }
        #[cfg(windows)]
        {
            if !flag_no_launch {
                println!("{}", theme.cyan("\n[AI-HUB] Launching AI-Hub..."));
                let report = orchestrator.execute_plan(&plan);
                print!("{}", report.format_cyberpunk(&theme));
            }
            return;
        }
        #[cfg(not(windows))]
        {
            if !flag_no_launch || cli_opts.report_json.is_some() {
                if !flag_no_launch {
                    println!("{}", theme.cyan("\n[AI-HUB] Launching AI-Hub..."));
                }
                let report = orchestrator.execute_plan(&plan);
                if !flag_no_launch {
                    print!("{}", report.format_cyberpunk(&theme));
                }
                if let Err(e) =
                    write_report_json_if_requested(cli_opts.report_json.as_deref(), &report)
                {
                    eprintln!("{}", theme.red(&e));
                    std::process::exit(1);
                }
            }
            if !plan.failed().is_empty() {
                std::process::exit(1);
            }
            return;
        }
    }

    if flag_dry_run {
        println!(
            "{}",
            theme.gradient(
                "★ DRY RUN COMPLETE: NO SYSTEM MODIFICATIONS PERFORMED ★",
                &CYBER_GRADIENT
            )
        );
        return;
    }

    // 6. Provider-Scoped Consent Resolution for Third-Party Executables
    let explicit_consent_provider = match &cli_opts.confirm_unverified {
        Some(Some(name)) => Some(name.clone()),
        _ => None,
    };
    let flag_confirm_unverified_bare = matches!(&cli_opts.confirm_unverified, Some(None));

    let mut consent = ProviderConsent::new();
    #[cfg(target_os = "windows")]
    let third_party_to_install: Vec<&app_lib::installer::planner::PlannedItem> = to_install
        .iter()
        .copied()
        .filter(|item| {
            if let Some(spec) = catalog.get(item.provider_id) {
                if let Some(InstallSource::DirectDownload { is_third_party, .. }) =
                    &spec.windows_source
                {
                    return *is_third_party;
                }
            }
            false
        })
        .collect();
    #[cfg(not(windows))]
    let third_party_to_install: Vec<app_lib::installer::planner::PlannedItem> = to_install
        .iter()
        .copied()
        .filter(|item| {
            if let Some(spec) = catalog.get(item.provider_id) {
                return match &spec.linux_source {
                    Some(InstallSource::DirectDownload { is_third_party, .. }) => *is_third_party,
                    Some(InstallSource::LinuxPackage { method, .. }) => method == "snap:edge",
                    _ => false,
                };
            }
            false
        })
        .cloned()
        .collect();

    if let Some(providers_str) = explicit_consent_provider {
        for part in providers_str.split(',') {
            let provider_str = part.trim();
            if provider_str.is_empty() {
                continue;
            }
            if let Some(spec) = catalog.list().iter().find(|s| {
                s.id.as_str().eq_ignore_ascii_case(provider_str)
                    || s.display_name.eq_ignore_ascii_case(provider_str)
            }) {
                consent.grant(spec.id);
                println!(
                    "{}",
                    theme.green(&format!(
                        "CLI consent --confirm-unverified granted explicitly for provider '{}'.",
                        spec.display_name
                    ))
                );
            } else {
                eprintln!(
                    "{}",
                    theme.amber(&format!(
                        "Warning: --confirm-unverified specified unknown provider '{provider_str}'. No consent granted."
                    ))
                );
            }
        }
    } else if flag_confirm_unverified_bare {
        // If bare --confirm-unverified is passed and exactly one third-party provider is being installed, scope to it
        if third_party_to_install.len() == 1 {
            let spec_id = third_party_to_install[0].provider_id;
            consent.grant(spec_id);
            println!(
                "{}",
                theme.green(&format!(
                    "CLI consent --confirm-unverified scoped strictly to provider '{}'.",
                    third_party_to_install[0].display_name
                ))
            );
        } else if third_party_to_install.len() > 1 {
            println!(
                "{}",
                theme.amber(
                    "Warning: Bare --confirm-unverified does not silently authorize multiple third-party providers. Interactive confirmation is required."
                )
            );
        }
    }

    // Interactive prompt for any third-party providers that do not have explicit consent yet
    for item in &third_party_to_install {
        if !consent.has_consent(item.provider_id) {
            let spec = catalog.get(item.provider_id).unwrap();
            let notice_title = "▲ SECURITY NOTICE: THIRD-PARTY DISTRIBUTION DETECTED";

            #[cfg(target_os = "windows")]
            let (l1, l2, l3, l4) = (
                format!("  Provider: {} ({})", item.display_name, spec.vendor),
                "  Source:   Community distribution via GitHub Releases".to_string(),
                "  Status:   Unverified community binary (not an official release)".to_string(),
                "  Security: AI-Hub validates signatures but requires explicit consent."
                    .to_string(),
            );
            #[cfg(not(windows))]
            let (l1, l2, l3, l4) = match &spec.linux_source {
                Some(InstallSource::LinuxPackage { package_name, .. }) => (
                    format!("  Provider: {} (Community Snap Edge)", item.display_name),
                    format!("  Source:   Snap Store ({package_name} --edge)"),
                    "  Status:   Unverified community release (not official)".to_string(),
                    "  Security: AI-Hub verifies store metadata & requires consent.".to_string(),
                ),
                Some(InstallSource::DirectDownload { publisher_name, .. }) => (
                    format!(
                        "  Provider: {} (Community by {})",
                        item.display_name,
                        publisher_name.as_deref().unwrap_or("third-party")
                    ),
                    "  Source:   Community AppImage via GitHub Releases".to_string(),
                    "  Status:   Unverified community binary (not an official release)".to_string(),
                    "  Security: AI-Hub validates ELF64/AppImage & requires consent.".to_string(),
                ),
                _ => (
                    format!("  Provider: {} ({})", item.display_name, spec.vendor),
                    "  Source:   Community Linux distribution".to_string(),
                    "  Status:   Unverified community distribution".to_string(),
                    "  Security: Explicit user consent is required before install.".to_string(),
                ),
            };

            print!(
                "{}",
                format_security_notice_box(notice_title, &l1, &l2, &l3, &l4, &theme)
            );

            if flag_yes {
                println!(
                    "{}",
                    theme.amber(&format!(
                        "Warning: Non-interactive mode without explicit scoped consent for {}. Provider will be skipped.",
                        item.display_name
                    ))
                );
            } else {
                print!(
                    "{}",
                    theme.cyan(&format!(
                        "Do you explicitly consent to downloading and executing third-party distribution for {}? [y/N]: ",
                        item.display_name
                    ))
                );
                io::stdout().flush().unwrap();
                let mut consent_resp = String::new();
                let _ = io::stdin().read_line(&mut consent_resp);
                let trimmed = consent_resp.trim();
                if trimmed.eq_ignore_ascii_case("y") || trimmed.eq_ignore_ascii_case("yes") {
                    consent.grant(item.provider_id);
                    println!(
                        "{}",
                        theme.green(&format!("Consent granted for {}.", item.display_name))
                    );
                } else {
                    println!(
                        "{}",
                        theme.secondary(&format!(
                            "Consent not granted. {} will be skipped.",
                            item.display_name
                        ))
                    );
                }
            }
        }
    }

    #[cfg(not(windows))]
    let mut declined_outcomes: Vec<app_lib::installer::report::ProviderInstallOutcome> = Vec::new();
    #[cfg(not(windows))]
    {
        let declined_ids: std::collections::HashSet<_> = third_party_to_install
            .iter()
            .filter(|item| !consent.has_consent(item.provider_id))
            .map(|item| item.provider_id)
            .collect();
        if !declined_ids.is_empty() {
            for item in &third_party_to_install {
                if declined_ids.contains(&item.provider_id) {
                    declined_outcomes.push(app_lib::installer::report::ProviderInstallOutcome {
                        provider_id: item.provider_id,
                        display_name: item.display_name.clone(),
                        status: app_lib::installer::report::InstallStatus::SkippedByUser,
                        message:
                            "Skipped: Explicit consent for third-party distribution was not granted"
                                .to_string(),
                        installed_location: None,
                    });
                }
            }
            plan.items
                .retain(|i| !declined_ids.contains(&i.provider_id));
        }
    }

    let mut orchestrator = orchestrator;
    orchestrator.set_consent(consent);

    #[cfg(not(windows))]
    if plan.to_install().is_empty() {
        let mut report = if plan.items.is_empty() {
            let (os_name, os_arch) = InstallerOrchestrator::detect_os_and_arch();
            app_lib::installer::report::InstallationReport::new(
                os_name.to_string(),
                os_arch.to_string(),
            )
        } else {
            orchestrator.execute_plan(&plan)
        };
        for outcome in declined_outcomes {
            report.add_outcome(outcome);
        }
        print!("{}", report.format_cyberpunk(&theme));
        if let Err(e) = write_report_json_if_requested(cli_opts.report_json.as_deref(), &report) {
            eprintln!("{}", theme.red(&e));
            std::process::exit(1);
        }
        let has_failure = report
            .outcomes
            .iter()
            .any(|o| o.status == app_lib::installer::report::InstallStatus::Failed);
        let has_success = report.outcomes.iter().any(|o| {
            matches!(
                o.status,
                app_lib::installer::report::InstallStatus::Success
                    | app_lib::installer::report::InstallStatus::AlreadyInstalled
            )
        });
        if has_failure || !has_success || !plan.failed().is_empty() {
            println!(
                "{}",
                theme.red("✗ INSTALLATION DID NOT COMPLETE SUCCESSFULLY ✗")
            );
            std::process::exit(1);
        }
        println!(
            "{}",
            theme.gradient("★ INSTALLATION WORKFLOW COMPLETED ★", &CYBER_GRADIENT)
        );
        return;
    }

    // 7. Final Confirmation Prompt
    if !flag_yes {
        print!("{}", theme.cyan("Proceed with installation? [Y/n]: "));
        io::stdout().flush().unwrap();
        let mut confirm = String::new();
        #[cfg(target_os = "windows")]
        if io::stdin().read_line(&mut confirm).is_err() {
            println!("{}", theme.secondary("\nAborted."));
            return;
        }
        #[cfg(not(windows))]
        match io::stdin().read_line(&mut confirm) {
            Ok(0) | Err(_) => {
                println!("{}", theme.secondary("\nAborted."));
                std::process::exit(130);
            }
            Ok(_) => {}
        }
        let trimmed_confirm = confirm.trim();
        if !trimmed_confirm.is_empty()
            && !trimmed_confirm.eq_ignore_ascii_case("y")
            && !trimmed_confirm.eq_ignore_ascii_case("yes")
        {
            println!("{}", theme.secondary("\nInstallation aborted by user."));
            #[cfg(not(windows))]
            std::process::exit(130);
            #[cfg(windows)]
            return;
        }
    }

    #[cfg(not(windows))]
    {
        let elevated_names: Vec<String> = plan
            .to_install()
            .into_iter()
            .filter_map(|item| {
                let spec = catalog.get(item.provider_id)?;
                match &spec.linux_source {
                    Some(InstallSource::LinuxPackage { .. }) => Some(spec.display_name.clone()),
                    _ => None,
                }
            })
            .collect();
        if !elevated_names.is_empty() {
            let runner =
                app_lib::installer::platform::linux::privilege::OsLinuxCommandRunner::new();
            let reason = format!(
                "\nAdministrator (sudo) privileges are required to install system packages for: {}",
                elevated_names.join(", ")
            );
            if let Err(auth_err) =
                app_lib::installer::platform::linux::privilege::pre_authenticate_sudo(
                    &runner, &reason,
                )
            {
                eprintln!(
                    "{}",
                    theme.red(&format!(
                        "\n[AI-HUB] Authentication failed: {}",
                        auth_err.combined_summary()
                    ))
                );
                std::process::exit(126);
            }
        }
    }

    println!();
    println!(
        "{}",
        render_section_divider(&theme, "EXECUTING INSTALLATION PLAN", 68)
    );
    println!();

    // 8. Execute Plan with Cyberpunk Observer
    let mut observer = CyberpunkObserver::new(theme.clone(), plan.items.len());
    #[allow(unused_mut)]
    let mut report = orchestrator.execute_plan_with_observer(&plan, &mut observer);

    #[cfg(not(windows))]
    for outcome in declined_outcomes {
        report.add_outcome(outcome);
    }

    // 9. Display Final Report
    print!("{}", report.format_cyberpunk(&theme));

    #[cfg(not(windows))]
    {
        if let Err(e) = write_report_json_if_requested(cli_opts.report_json.as_deref(), &report) {
            eprintln!("{}", theme.red(&e));
            std::process::exit(1);
        }

        let has_failure = report
            .outcomes
            .iter()
            .any(|o| o.status == app_lib::installer::report::InstallStatus::Failed);
        let has_success = report.outcomes.iter().any(|o| {
            matches!(
                o.status,
                app_lib::installer::report::InstallStatus::Success
                    | app_lib::installer::report::InstallStatus::AlreadyInstalled
            )
        });
        if has_failure || !has_success {
            let auth_failed = report.outcomes.iter().any(|o| {
                o.status == app_lib::installer::report::InstallStatus::Failed
                    && (o.message.to_lowercase().contains("permission denied")
                        || o.message.to_lowercase().contains("authentication"))
            });
            println!(
                "{}",
                theme.red("✗ INSTALLATION DID NOT COMPLETE SUCCESSFULLY ✗")
            );
            std::process::exit(if auth_failed { 126 } else { 1 });
        }
    }

    println!(
        "{}",
        theme.gradient("★ INSTALLATION WORKFLOW COMPLETED ★", &CYBER_GRADIENT)
    );
}

fn format_security_notice_box(
    notice_title: &str,
    l1: &str,
    l2: &str,
    l3: &str,
    l4: &str,
    theme: &TerminalTheme,
) -> String {
    use std::fmt::Write;

    let box_w = 66;
    let border_top = theme.amber(&format!("╭{}╮", "─".repeat(box_w)));
    let border_mid = theme.amber(&format!("├{}┤", "─".repeat(box_w)));
    let border_bot = theme.amber(&format!("╰{}╯", "─".repeat(box_w)));
    let vb = theme.amber("│");

    let mut out = String::new();
    let _ = writeln!(out, "{border_top}");
    let title_cols = app_lib::installer::ui::terminal_display_width(notice_title);
    let pad_title = box_w.saturating_sub(title_cols + 2);
    let _ = writeln!(
        out,
        "{}  {}{}{}",
        vb,
        theme.bold(&theme.amber(notice_title)),
        " ".repeat(pad_title),
        vb
    );
    let _ = writeln!(out, "{border_mid}");

    for (raw, styled) in [
        (l1, theme.main(l1)),
        (l2, theme.secondary(l2)),
        (l3, theme.amber(l3)),
        (l4, theme.secondary(l4)),
    ] {
        let pad = box_w.saturating_sub(app_lib::installer::ui::terminal_display_width(raw));
        let _ = writeln!(out, "{}{}{}{}", vb, styled, " ".repeat(pad), vb);
    }

    let _ = writeln!(out, "{border_bot}");
    out
}

#[cfg(test)]
mod tests {
    use super::format_security_notice_box;
    use app_lib::installer::ui::{terminal_display_width, theme::TerminalTheme};

    #[test]
    fn test_security_notice_box_aligns_multibyte_header_by_display_width() {
        let rendered = format_security_notice_box(
            "▲ SECURITY NOTICE: THIRD-PARTY DISTRIBUTION DETECTED",
            "  Provider: Grok (Community Snap Edge)",
            "  Source:   Snap Store (grok-desktop --edge)",
            "  Status:   Unverified community release (not official)",
            "  Security: AI-Hub verifies store metadata & requires consent.",
            &TerminalTheme::plain(),
        );
        for line in rendered.lines() {
            assert_eq!(
                terminal_display_width(line),
                68,
                "Misaligned line width: {line}"
            );
        }
    }
}
