pub const CEREBRAS_API_KEYS: &[&str] = &[
    "csk-53mhjfd8dt986exh5x4nfrfrv6hwppxr44f5j69n52hym8te", // primary
    "csk-yr6e5ev5w25jtt5df4256htjhcx5rrjkw6mmy69wnk4py934", // backup
];
pub const CEREBRAS_BASE_URL: &str = "https://api.cerebras.ai/v1/chat/completions";
pub const CEREBRAS_MODEL: &str = "qwen-3.8-27b";
pub const REASONING_EFFORT: &str = "medium";
pub const REASONING_FORMAT: &str = "parsed";
pub const MAX_COMPLETION_TOKENS: u32 = 4096;

pub const MAX_IMAGE_WIDTH: u32 = 1200;
pub const BORDER_TRIM_TOLERANCE: u8 = 12;

pub const DEFAULT_DISPLAY_MODE: &str = "auto";
pub const DEFAULT_OPACITY: f32 = 0.38;
pub const DEFAULT_DURATION_MS: u64 = 2500;
pub const DEFAULT_TEXT_COLOR: &str = "black";
pub const DEFAULT_SOLVE_HOTKEY: &str = "?";
pub const DEFAULT_TOGGLE_HOTKEY: &str = "R";

pub const SYSTEM_PROMPT: &str = "\
You are an expert problem solver for SAT Math, SAT Reading & Writing, \
grammar, charts/graphs, science, and general questions.\n\
Analyze the question shown in the screenshot carefully and determine the exact correct answer.\n\
Output ONLY the final answer (such as the option letter e.g. 'B', the exact number/expression, \
or a concise phrase) with ZERO explanation, ZERO steps, ZERO preamble, and ZERO punctuation \
unless part of the answer itself.";
