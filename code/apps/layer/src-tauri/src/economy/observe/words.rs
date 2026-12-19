//! The words a shell command is read by: TokenEconomizer's `GENERIC`
//! vocabulary, which covers every ecosystem at once.

pub(super) const INTERPRETERS: &[&str] = &[
    "python", "python2", "python3", "pypy", "pypy3", "py", "node", "nodejs", "deno", "bun", "tsx", "ts-node", "ruby",
    "perl", "php", "Rscript", "julia", "lua", "elixir",
];
pub(super) const RUNNER_HEADS: &[&str] = &[
    "pytest",
    "py.test",
    "tox",
    "nox",
    "nosetests",
    "trial",
    "jest",
    "vitest",
    "mocha",
    "playwright",
    "cypress",
    "ava",
    "karma",
    "rspec",
    "phpunit",
    "ctest",
    "bats",
];
pub(super) const RUNNER_MODULES: &[&str] = &["pytest", "unittest", "nose", "django", "tox", "nox"];
pub(super) const PACKAGE_TOOLS: &[&str] = &[
    "pip", "pip3", "conda", "mamba", "poetry", "pipenv", "uv", "apt", "apt-get", "npm", "yarn", "pnpm", "corepack",
    "gem", "bundle", "composer", "cargo", "go", "mvn", "gradle", "dotnet", "brew", "rustup", "pyenv", "nvm", "asdf",
];
pub(super) const TASK_HEADS: &[&str] = &[
    "make", "npm", "yarn", "pnpm", "bun", "cargo", "go", "mvn", "gradle", "gradlew", "dotnet", "mix", "swift", "rake",
];
pub(super) const BUILD_HEADS: &[&str] = &[
    "make",
    "cmake",
    "ninja",
    "bazel",
    "tsc",
    "eslint",
    "prettier",
    "ruff",
    "flake8",
    "pylint",
    "mypy",
    "pyright",
    "black",
    "isort",
    "golangci-lint",
    "gcc",
    "g++",
    "clang",
    "javac",
    "webpack",
    "vite",
    "pre-commit",
    "shellcheck",
    "biome",
    "oxlint",
    "swiftlint",
    "rubocop",
];
/// `<tool> build`, `npm run lint`: what counts as building or checking.
pub(super) const BUILD_SUBS: &[&str] = &[
    "build",
    "check",
    "compile",
    "lint",
    "vet",
    "typecheck",
    "type-check",
    "clippy",
    "package",
    "verify",
    "fmt",
    "format",
];
pub(super) const RUN_SCRIPT_HEADS: &[&str] = &["npm", "yarn", "pnpm", "bun"];
pub(super) const FETCH_HEADS: &[&str] = &["curl", "wget"];
pub(super) const GIT_FETCH_SUBS: &[&str] = &["fetch", "clone", "pull", "ls-remote"];
/// Launchers whose `run`/`exec` verb stays in the form.
pub(super) const TOOL_RUNNERS: &[&str] =
    &["poetry", "pipenv", "uv", "pdm", "hatch", "rye", "npx", "bundle", "yarn", "pnpm"];
/// Wrappers a command can be typed behind, with their options that take a
/// value: `sudo -u bob pytest` is a pytest run.
pub(super) const PREFIX_HEADS: &[(&str, &[&str])] = &[
    ("sudo", &["-u", "-g", "-p", "-C", "-D", "-R", "-r", "-t", "-T", "-U", "--user", "--group", "--chdir"]),
    ("env", &["-u", "-C", "-S", "--unset", "--chdir", "--split-string"]),
    ("time", &["-f", "-o", "--format", "--output"]),
    ("exec", &["-a"]),
    ("nice", &["-n", "--adjustment"]),
    ("nohup", &[]),
    ("timeout", &["-s", "-k", "--signal", "--kill-after"]),
];
/// Segments that neither add evidence nor change the output.
pub(super) const PASSTHROUGH: &[&str] =
    &["cd", "echo", "head", "tail", "cat", "sort", "uniq", "tee", "true", "printf", "less", "more"];
