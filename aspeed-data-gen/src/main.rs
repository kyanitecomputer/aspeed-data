//! ASPEED SoC PAC generator (`aspeed-data-gen`).
//!
//! Reads chip definitions from `data/chips/<chip>.yaml` and register
//! descriptions from `data/registers/<block>.yaml`, constructs a chiptool IR,
//! applies transforms, and renders the generated PAC.
//!
//! # Multi-chip output
//!
//! Each chip YAML is rendered into a separate Rust module file under
//! `aspeed-pac/src/chips/<chip>.rs`.  A feature-gated `lib.rs` re-exports
//! the selected chip's symbols.
//!
//! Chip-to-feature mapping (chip YAML `name` field → Cargo feature):
//! - `AST2600`     → `ast2600`
//! - `AST2700_SSP` → `ast2700-ssp`
//! - `AST2700_TSP` → `ast2700-tsp`
//!
//! # Usage
//!
//! ```sh
//! cargo run -p aspeed-data-gen    # regenerate PAC
//! dagger call generate            # regenerate + rustfmt (recommended)
//! ```

mod chip;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};
use chiptool::generate::go::{GoGenerator, GoOptions};
use chiptool::generate::rust::{CommonModule, DefmtOption, Options, RustArch};
use chiptool::generate::CodeGenerator;
use chiptool::ir::{
    Block, BlockItemInner, Device, Enum, FieldSet, Interrupt, Peripheral, IR,
};
use chiptool::generate::rust::render as rust_render;
use chiptool::transform::expand_extends::ExpandExtends;
use chiptool::transform::sort::Sort;

fn main() -> Result<()> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));

    // The crate lives at <repo>/aspeed-data-gen/; data lives at <repo>/data/.
    let workspace_dir = manifest_dir
        .parent()
        .context("aspeed-data-gen has no parent dir")?;

    let data_dir = workspace_dir.join("data");

    // Rust PAC output directory.
    let pac_src_dir = workspace_dir.join("aspeed-pac").join("src");
    // Go PAC output directory (one .gen.go per peripheral block, per chip).
    let go_pac_dir = workspace_dir.join("aspeed-go-pac");

    eprintln!("aspeed-data-gen");
    eprintln!("  data dir   : {}", data_dir.display());
    eprintln!("  rust output: {}", pac_src_dir.display());
    eprintln!("  go output  : {}", go_pac_dir.display());

    std::fs::create_dir_all(&pac_src_dir)?;
    let chips_subdir = pac_src_dir.join("chips");
    std::fs::create_dir_all(&chips_subdir)?;
    std::fs::create_dir_all(&go_pac_dir)?;

    // Process every *.yaml in data/chips/ (sorted, deterministic).
    let chips_dir = data_dir.join("chips");
    let mut entries: Vec<_> = std::fs::read_dir(&chips_dir)
        .with_context(|| format!("reading {}", chips_dir.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("yaml"))
        .collect();
    entries.sort_by_key(|e| e.path());

    let mut chip_infos: Vec<(String, String)> = Vec::new(); // (chip_name, feature_flag)

    for entry in &entries {
        let path = entry.path();
        eprintln!("  chip: {}", path.display());

        let (chip, ir) = load_chip(&path, &data_dir)?;
        let feature = chip_name_to_feature(&chip.name);
        write_rust(&chip, &ir, &feature, &chips_subdir)?;
        write_go(&chip.name, &ir, &go_pac_dir)?;
        chip_infos.push((chip.name, feature));
    }

    // Generate the feature-gated lib.rs.
    let lib_rs = generate_lib_rs(&chip_infos);
    let lib_path = pac_src_dir.join("lib.rs");
    write_if_changed(&lib_path, &lib_rs)
        .with_context(|| format!("writing {}", lib_path.display()))?;
    eprintln!("    wrote  : {}", lib_path.display());

    eprintln!("  done ({} chip(s))", chip_infos.len());
    Ok(())
}

// ── Per-chip processing ───────────────────────────────────────────────────────

/// Read a chip YAML and the register YAMLs it names into one IR.
fn load_chip(chip_path: &Path, data_dir: &Path) -> Result<(chip::ChipDef, IR)> {
    let yaml = std::fs::read_to_string(chip_path)
        .with_context(|| format!("reading {}", chip_path.display()))?;
    let chip: chip::ChipDef = serde_yaml::from_str(&yaml)
        .with_context(|| format!("parsing {}", chip_path.display()))?;

    let mut ir = IR::new();
    let mut loaded = BTreeSet::new();
    for block_ref in chip.peripherals.iter().filter_map(|p| p.block.as_deref()) {
        let (file_stem, _) = block_ref
            .split_once("::")
            .with_context(|| format!("block ref '{block_ref}' must contain '::'"))?;
        if !loaded.insert(file_stem) {
            continue;
        }
        let reg_path = data_dir.join("registers").join(format!("{file_stem}.yaml"));
        eprintln!("    registers: {}", reg_path.display());
        let reg_yaml = std::fs::read_to_string(&reg_path)
            .with_context(|| format!("reading {}", reg_path.display()))?;
        let mut reg_ir: IR = serde_yaml::from_str(&reg_yaml)
            .with_context(|| format!("parsing {}", reg_path.display()))?;
        namespace_ir(&mut reg_ir, file_stem);
        ir.merge(reg_ir);
    }

    let device = Device {
        nvic_priority_bits: chip.nvic_priority_bits,
        peripherals: chip
            .peripherals
            .iter()
            .filter(|p| p.block.is_some())
            .map(|p| Peripheral {
                name: p.name.clone(),
                description: p.description.clone(),
                base_address: p.address,
                array: None,
                block: p.block.clone(),
                interrupts: BTreeMap::new(),
            })
            .collect(),
        interrupts: chip
            .interrupts
            .iter()
            .map(|i| Interrupt {
                name: i.name.clone(),
                description: i.description.clone(),
                value: i.number,
            })
            .collect(),
    };
    ir.devices.insert(chip.name.clone(), device);

    ExpandExtends {}.run(&mut ir).context("ExpandExtends")?;
    Sort {}.run(&mut ir).context("Sort")?;
    Ok((chip, ir))
}

/// Write the Rust module of a chip to `out_dir/<module>.rs`.
fn write_rust(chip: &chip::ChipDef, ir: &IR, feature: &str, out_dir: &Path) -> Result<()> {
    // Select architecture backend from chip YAML.
    let arch = match chip.arch.as_str() {
        "riscv" => RustArch::RiscV,
        "bare" => RustArch::Bare,
        _ => RustArch::CortexM,
    };

    // Render to Rust.
    let opts = Options::new()
        .with_common_module(CommonModule::Builtin)
        .with_defmt(DefmtOption::Feature("defmt".to_owned()))
        .with_skip_no_std(false)
        .with_arch(arch);
    let tokens = rust_render(ir, &opts).context("generate::render")?;
    let raw = tokens.to_string();
    let parsed = syn::parse_file(&raw).context("syn failed to parse generated code")?;
    let formatted = prettyplease::unparse(&parsed);

    let module_name = feature_to_module(feature);
    // Strip only `#![no_std]` — it's a crate-level attr that's invalid in
    // module files.  All other inner attrs (e.g. `#![allow(...)]`) are kept
    // because they apply to the module when included via `#[path = "..."]`.
    let module_content: String = formatted
        .lines()
        .filter(|l| l.trim() != "#![no_std]")
        .collect::<Vec<_>>()
        .join("\n");
    let module_content = format!(
        "// Generated by aspeed-data-gen. DO NOT EDIT.\n{}\n",
        module_content.trim_start_matches('\n')
    );

    let out_path = out_dir.join(format!("{}.rs", module_name));
    write_if_changed(&out_path, &module_content)
        .with_context(|| format!("writing {}", out_path.display()))?;
    eprintln!("    wrote  : {}", out_path.display());

    Ok(())
}

/// Names of peripherals that stay in upper case in Go.
const GO_INITIALISMS: &[&str] = &[
    "ACRY", "ADC", "AHBC", "ALM", "AXI", "BAR", "BIST", "BMC", "BSRAM", "BT", "DP", "DPMCU", "DPTX", "DQS", "EHCI", "EMMC", "ESPI",
    "FMC", "FSI", "FTGMAC100", "GFX", "GFX2D", "GPIO18", "GPMCU", "H2X", "HACE", "HMAC", "HPD", "I2CS", "I3CDMA", "IBT", "INTC",
    "IPC", "KCS", "LED", "MBOX", "MCTP", "MCU", "MMBI", "MSI", "NCSI", "OTP", "PCC", "PCIEH", "PECI", "RAS", "RGMII", "RMII", "RSA",
    "RTC", "SCU", "SDHCI", "SDMC", "SEC", "SGPIO", "SHA", "SLI", "SMC", "SOC", "SSP", "SWVIC", "TSP", "UDMA", "UFS", "UHCI",
    "USBDEV", "USBHID", "USBHUB", "VUART", "WDT", "XDMA", "XLPC", "XMBOX", "XVUART",
];

/// Write the Go package of a chip to a directory of its name in `go_pac_dir`.
///
/// The registers are accessed through `src.kyanite.computer/aspeed-go/reg`.
fn write_go(chip: &str, ir: &IR, go_pac_dir: &Path) -> Result<()> {
    let package_name = chip.to_lowercase().replace(['_', '-'], "");
    let out_dir = go_pac_dir.join(&package_name);
    std::fs::create_dir_all(&out_dir)?;

    let opts = GoOptions {
        package_name,
        package_doc: format!("gives access to the registers of the {chip}."),
        reg_import: "src.kyanite.computer/aspeed-go/reg".to_string(),
        initialisms: GO_INITIALISMS.iter().map(|s| s.to_string()).collect(),
    };
    let files = GoGenerator.generate(ir, &opts).context("GoGenerator::generate")?;

    // Files of modules that the chip no longer uses.
    for entry in std::fs::read_dir(&out_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_string_lossy().ends_with(".gen.go") && !files.iter().any(|(f, _)| name == f.as_str()) {
            std::fs::remove_file(entry.path())?;
        }
    }
    for (filename, content) in &files {
        let out_path = out_dir.join(filename);
        write_if_changed(&out_path, content)
            .with_context(|| format!("writing {}", out_path.display()))?;
        eprintln!("    wrote  : {}", out_path.display());
    }

    Ok(())
}

// ── Feature flag mapping ──────────────────────────────────────────────────────

fn chip_name_to_feature(name: &str) -> String {
    name.to_lowercase().replace('_', "-")
}

fn feature_to_module(feature: &str) -> String {
    feature.replace('-', "_")
}

// ── lib.rs generation ─────────────────────────────────────────────────────────

fn generate_lib_rs(chips: &[(String, String)]) -> String {
    let mut out = String::new();
    out.push_str("// Generated by aspeed-data-gen.  DO NOT EDIT.\n");
    out.push_str("// Re-run `cargo run -p aspeed-data-gen` to regenerate.\n\n");
    out.push_str("#![no_std]\n\n");

    // Include each chip module under its feature flag.
    for (chip_name, feature) in chips {
        let module = feature_to_module(feature);
        out.push_str(&format!("// {}\n", chip_name));
        out.push_str(&format!("#[cfg(feature = \"{}\")]\n", feature));
        out.push_str(&format!("#[path = \"chips/{}.rs\"]\n", module));
        out.push_str(&format!("mod {};\n", module));
        // Re-export everything from the selected chip module.
        out.push_str(&format!("#[cfg(feature = \"{}\")]\n", feature));
        out.push_str(&format!("pub use {}::*;\n\n", module));
    }

    out
}

// ── IR namespacing ────────────────────────────────────────────────────────────

fn namespace_ir(ir: &mut IR, prefix: &str) {
    let pfx = |name: &str| -> String { format!("{}::{}", prefix, name) };

    let old_blocks: BTreeMap<String, Block> = std::mem::take(&mut ir.blocks);
    for (k, v) in old_blocks {
        ir.blocks.insert(pfx(&k), v);
    }
    let old_fieldsets: BTreeMap<String, FieldSet> = std::mem::take(&mut ir.fieldsets);
    for (k, v) in old_fieldsets {
        ir.fieldsets.insert(pfx(&k), v);
    }
    let old_enums: BTreeMap<String, Enum> = std::mem::take(&mut ir.enums);
    for (k, v) in old_enums {
        ir.enums.insert(pfx(&k), v);
    }

    for block in ir.blocks.values_mut() {
        if let Some(ext) = &mut block.extends {
            *ext = pfx(ext);
        }
        for item in &mut block.items {
            match &mut item.inner {
                BlockItemInner::Register(reg) => {
                    if let Some(fs) = &mut reg.fieldset {
                        *fs = pfx(fs);
                    }
                }
                BlockItemInner::Block(b) => {
                    b.block = pfx(&b.block);
                }
            }
        }
    }

    for fieldset in ir.fieldsets.values_mut() {
        if let Some(ext) = &mut fieldset.extends {
            *ext = pfx(ext);
        }
        for field in &mut fieldset.fields {
            if let Some(e) = &mut field.enumm {
                *e = pfx(e);
            }
        }
    }
}

// ── Utilities ─────────────────────────────────────────────────────────────────

fn write_if_changed(path: &Path, content: &str) -> Result<()> {
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing == content {
            return Ok(());
        }
    }
    std::fs::write(path, content)?;
    Ok(())
}
