use bitloom::{arch, flow};
use std::collections::HashMap;
use std::time::Instant;

const HELP: &str = "bitloom - Verilog to bitstream

usage: bitloom-cli build <file.v>... [--top NAME] [--seed N] [--effort X] [--asm prog.s] [--prove] [-o out.blm]
       bitloom-cli info  <file.blm>

Files read with $readmemh are looked up next to the first source file.";

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("build") => build(&args[1..]),
        Some("info") => info(args.get(1).ok_or(HELP)?),
        _ => Err(HELP.into()),
    }
}

fn info(path: &str) -> Result<(), String> {
    let data = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let (a, c) = bitloom::bits::decode(&data)?;
    let f = bitloom::fabric::Fabric::new(&a, &c)?;
    println!(
        "{}x{} device: {} combinational LUTs, {} registers, {} block RAMs, {} inputs, {} outputs",
        a.w, a.h, f.comb.len(), f.regs.len(), f.rams.len(), f.inputs.len(), f.outputs.len()
    );
    Ok(())
}

fn build(args: &[String]) -> Result<(), String> {
    let (mut srcs, mut top, mut seed, mut effort, mut out, mut prove, mut asm) = (vec![], None, 1, 1.0, None, false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--top" => top = Some(val()?),
            "--seed" => seed = val()?.parse().map_err(|_| "bad --seed")?,
            "--effort" => effort = val()?.parse().map_err(|_| "bad --effort")?,
            "--asm" => asm = Some(val()?),
            "--prove" => prove = true,
            "-o" => out = Some(val()?),
            _ => srcs.push(a.clone()),
        }
    }
    let first = srcs.first().ok_or(HELP)?;
    let mut text = String::new();
    for s in &srcs {
        text += &std::fs::read_to_string(s).map_err(|e| format!("{s}: {e}"))?;
        text.push('\n');
    }
    let mut files = HashMap::new();
    let dir = std::path::Path::new(first).parent().unwrap_or(std::path::Path::new("."));
    for e in std::fs::read_dir(if dir.as_os_str().is_empty() { ".".as_ref() } else { dir }).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.ends_with(".hex") || n.ends_with(".mem") {
            files.insert(n, std::fs::read_to_string(e.path()).unwrap_or_default());
        }
    }
    if let Some(p) = asm {
        let text = std::fs::read_to_string(&p).map_err(|e| format!("{p}: {e}"))?;
        let words = bitloom::asm::assemble(&text).map_err(|e| format!("{p}:{e}"))?;
        files.insert("prog.hex".into(), bitloom::asm::hex(&words));
    }
    let t = Instant::now();
    let (d, nl) = flow::front(&text, top.as_deref(), &files).map_err(|e| format!("{first}:{e}"))?;
    d.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    let u = flow::usage(&nl);
    println!("synthesis  {:>7.0?}  {} AND nodes -> {} LUTs ({} with carry), {} flip-flops, {} block RAMs, depth {}", t.elapsed(), d.aig.ands(), u.luts, u.carries, u.ffs, u.rams, nl.depth);
    let t = Instant::now();
    let b = flow::back(&nl, seed, effort)?;
    let name = arch::DEVICES.iter().find(|x| x.1 == b.arch.w).unwrap().0;
    println!("layout     {:>7.0?}  {name} ({}x{}), {} placement rounds, {} routing rounds", t.elapsed(), b.arch.w, b.arch.h, b.place_rounds, b.route_rounds);
    println!("timing     {:.2} ns, {:.1} MHz", b.report.period, 1000.0 / b.report.period);
    for (c, at) in &b.report.path {
        println!("             {at:>6.2} ns  {}", nl.cells[*c as usize].name);
    }
    if prove {
        let t = Instant::now();
        let (a, c) = bitloom::bits::decode(&b.bitstream)?;
        let p = bitloom::prove::prove(&d, &nl, &a, &b.sites, &bitloom::fabric::Fabric::new(&a, &c)?)?;
        println!("proof      {:>7.0?}  all {} functions in the bitstream equal the source", t.elapsed(), p.functions);
    }
    if let Some(o) = out {
        std::fs::write(&o, &b.bitstream).map_err(|e| format!("{o}: {e}"))?;
        println!("bitstream  {} bytes -> {o}", b.bitstream.len());
    }
    Ok(())
}
