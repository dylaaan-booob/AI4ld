use super::Cli;
use clap::{Command, CommandFactory};
use std::{fmt::Write, fs, path::Path};

fn append_help(command: &mut Command, output: &mut String) {
    let name = command
        .get_bin_name()
        .unwrap_or_else(|| command.get_name())
        .to_owned();
    writeln!(
        output,
        "\n## `{name}`\n\n```text\n{}\n```",
        command
            .render_long_help()
            .to_string()
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
    )
    .unwrap();
    for child in command
        .get_subcommands_mut()
        .filter(|cmd| cmd.get_name() != "help")
    {
        append_help(child, output);
    }
}

#[test]
fn cli_reference_is_current() {
    let mut command = Cli::command();
    command.build();
    let mut generated = format!(
        "# AI4ld CLI {}\n\n由 clap 原生帮助生成。在仓库根目录运行 `AI4LD_UPDATE_REFERENCE=1 cargo test --locked -p ai4ld-cli cli_reference_is_current` 以更新。\n",
        command.get_version().unwrap()
    );
    append_help(&mut command, &mut generated);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/cli/reference.md");
    if std::env::var("AI4LD_UPDATE_REFERENCE").as_deref() == Ok("1") {
        fs::write(&path, &generated).unwrap();
    }
    assert_eq!(
        fs::read_to_string(&path).unwrap_or_default(),
        generated,
        "请执行 AI4LD_UPDATE_REFERENCE=1 cargo test --locked -p ai4ld-cli cli_reference_is_current"
    );
}
