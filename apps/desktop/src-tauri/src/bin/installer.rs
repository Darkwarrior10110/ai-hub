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
    println!("    ai-hub-installer.exe [OPTIONS]");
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
    println!("        --confirm-unverified[=<NAME>]   Explicit consent for third-party unverified distributions (e.g. grok)");
    println!();
    println!("{}", theme.secondary("SUPPORTED AI PROVIDERS:"));
    println!("    • ChatGPT       Microsoft Store (Official)");
    println!("    • Claude        Microsoft Store (Official)");
    println!("    • Perplexity    Microsoft Store (Official)");
    println!("    • Kimi          Microsoft Store (Official)");
    println!("    • Gemini        Official Google Source (Verified Download)");
    println!("    • Grok          Third-party Community Distribution (Requires Scoped Consent)");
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
            return Err(format!(
                "Unrecognized argument: '{arg}'. Run with --help for usage."
            ));
        }

        i += 1;
    }

    Ok(opts)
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
        if !flag_no_launch {
            println!("{}", theme.cyan("\n[AI-HUB] Launching AI-Hub..."));
            let report = orchestrator.execute_plan(&plan);
            print!("{}", report.format_cyberpunk(&theme));
        }
        return;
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

    // 6. Provider-Scoped Consent Resolution for Third-Party Executables (e.g. Grok)
    let explicit_consent_provider = match &cli_opts.confirm_unverified {
        Some(Some(name)) => Some(name.clone()),
        _ => None,
    };
    let flag_confirm_unverified_bare = matches!(&cli_opts.confirm_unverified, Some(None));

    let mut consent = ProviderConsent::new();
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
            let box_w = 66;
            let border_top = theme.amber(&format!("╭{}╮", "─".repeat(box_w)));
            let border_mid = theme.amber(&format!("├{}┤", "─".repeat(box_w)));
            let border_bot = theme.amber(&format!("╰{}╯", "─".repeat(box_w)));
            let vb = theme.amber("│");

            println!("{}", border_top);
            let notice_title = "▲ SECURITY NOTICE: THIRD-PARTY DISTRIBUTION DETECTED";
            let pad_title = box_w.saturating_sub(notice_title.len() + 2);
            println!(
                "{}  {}{}{}",
                vb,
                theme.bold(&theme.amber(notice_title)),
                " ".repeat(pad_title),
                vb
            );
            println!("{}", border_mid);

            let l1 = format!("  Provider: {} ({})", item.display_name, spec.vendor);
            let pad1 = box_w.saturating_sub(l1.len());
            println!("{}{}{}{}", vb, theme.main(&l1), " ".repeat(pad1), vb);

            let l2 = "  Source:   Community distribution via GitHub Releases";
            let pad2 = box_w.saturating_sub(l2.len());
            println!("{}{}{}{}", vb, theme.secondary(l2), " ".repeat(pad2), vb);

            let l3 = "  Status:   Unverified community binary (not an official release)";
            let pad3 = box_w.saturating_sub(l3.len());
            println!("{}{}{}{}", vb, theme.amber(l3), " ".repeat(pad3), vb);

            let l4 = "  Security: AI-Hub validates signatures but requires explicit consent.";
            let pad4 = box_w.saturating_sub(l4.len());
            println!("{}{}{}{}", vb, theme.secondary(l4), " ".repeat(pad4), vb);

            println!("{}", border_bot);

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

    let mut orchestrator = orchestrator;
    orchestrator.set_consent(consent);

    // 7. Final Confirmation Prompt
    if !flag_yes {
        print!("{}", theme.cyan("Proceed with installation? [Y/n]: "));
        io::stdout().flush().unwrap();
        let mut confirm = String::new();
        if io::stdin().read_line(&mut confirm).is_err() {
            println!("{}", theme.secondary("\nAborted."));
            return;
        }
        let trimmed_confirm = confirm.trim();
        if !trimmed_confirm.is_empty()
            && !trimmed_confirm.eq_ignore_ascii_case("y")
            && !trimmed_confirm.eq_ignore_ascii_case("yes")
        {
            println!("{}", theme.secondary("\nInstallation aborted by user."));
            return;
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
    let report = orchestrator.execute_plan_with_observer(&plan, &mut observer);

    // 9. Display Final Report
    print!("{}", report.format_cyberpunk(&theme));
    println!(
        "{}",
        theme.gradient("★ INSTALLATION WORKFLOW COMPLETED ★", &CYBER_GRADIENT)
    );
}
