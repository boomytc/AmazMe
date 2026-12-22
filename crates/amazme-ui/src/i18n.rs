//! Compile-time complete bilingual (Chinese / English) localization tables for AmazMe.
//!
//! Every user-facing label, placeholder, status, empty state, error CTA, and native menu title
//! is defined as a required field on [`LocaleTable`], guaranteeing 100% parity between [`ZH_CN`]
//! and [`EN_US`] at compile time with zero runtime JSON parsing.

use amazme_core::{
    ApprovalModePreset, LanguagePreference, ResolvedLocale, SubagentStatus, ThinkingLevel,
};
use chrono::{DateTime, Utc};
#[cfg(target_os = "macos")]
use std::sync::OnceLock;

/// Localized native macOS/desktop menu bar strings exported for `amazme-app`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuStrings {
    pub app_name: &'static str,
    pub settings: &'static str,
    pub quit: &'static str,
    pub file: &'static str,
    pub new_session: &'static str,
    pub open_workspace: &'static str,
    pub close_session: &'static str,
    pub edit: &'static str,
    pub undo: &'static str,
    pub redo: &'static str,
    pub cut: &'static str,
    pub copy: &'static str,
    pub paste: &'static str,
    pub select_all: &'static str,
    pub view: &'static str,
    pub command_palette: &'static str,
    pub toggle_sidebar: &'static str,
    pub toggle_inspector: &'static str,
    pub focus_terminal: &'static str,
    pub focus_input: &'static str,
    pub switch_model: &'static str,
    pub cycle_permission_mode: &'static str,
    pub toggle_theme: &'static str,
}

/// Complete compile-time verified UI string dictionary.
#[derive(Debug, Clone, Copy)]
pub struct LocaleTable {
    pub locale: ResolvedLocale,
    pub menu: MenuStrings,

    // Common actions
    pub common_save: &'static str,
    pub common_cancel: &'static str,
    pub common_close: &'static str,
    pub common_copy: &'static str,
    pub common_copied: &'static str,
    pub common_refresh: &'static str,
    pub common_clear: &'static str,
    pub common_edit: &'static str,
    pub common_delete: &'static str,
    pub common_retry: &'static str,
    pub common_search: &'static str,
    pub common_confirm: &'static str,
    pub common_enabled: &'static str,
    pub common_disabled: &'static str,

    // Titlebar & status bar
    pub titlebar_inbox: &'static str,
    pub titlebar_command: &'static str,
    pub status_local_folder: &'static str,
    pub status_sessions: &'static str,
    pub status_pending: &'static str,

    // Sidebar
    pub sidebar_workspaces: &'static str,
    pub sidebar_add_workspace: &'static str,
    pub sidebar_open_folder_prompt: &'static str,
    pub sidebar_no_workspace: &'static str,
    pub sidebar_new_session_prefix: &'static str,
    pub sidebar_new_session_suffix: &'static str,
    pub sidebar_sessions: &'static str,
    pub sidebar_pinned: &'static str,
    pub sidebar_other_sessions: &'static str,
    pub sidebar_no_sessions: &'static str,
    pub sidebar_history: &'static str,
    pub sidebar_no_history: &'static str,
    pub sidebar_rename_placeholder: &'static str,
    pub sidebar_confirm_close: &'static str,
    pub sidebar_settings: &'static str,
    pub sidebar_show_less: &'static str,
    pub sidebar_new_engine_label: &'static str,
    pub sidebar_history_search_placeholder: &'static str,
    pub sidebar_history_filter_main: &'static str,
    pub sidebar_history_filter_all: &'static str,
    pub sidebar_history_no_match: &'static str,
    pub sidebar_history_resuming: &'static str,
    pub sidebar_action_pin: &'static str,
    pub sidebar_action_unpin: &'static str,
    pub sidebar_action_rename: &'static str,
    pub sidebar_action_close: &'static str,
    pub sidebar_action_confirm_close: &'static str,
    pub sidebar_subagent_badge: &'static str,

    // Composer
    pub composer_placeholder_enter: &'static str,
    pub composer_placeholder_cmd_enter: &'static str,
    pub composer_attach_file: &'static str,
    pub composer_attach_active_file: &'static str,
    pub composer_no_files_found: &'static str,
    pub composer_model_default: &'static str,
    pub composer_model_search: &'static str,
    pub composer_model_favorites: &'static str,
    pub composer_model_recent: &'static str,
    pub composer_model_all: &'static str,
    pub composer_model_empty: &'static str,
    pub composer_provider_default: &'static str,
    pub composer_thinking_prefix: &'static str,
    pub composer_thinking_title: &'static str,
    pub composer_permission_title: &'static str,
    pub composer_permission_full_auto_warn: &'static str,
    pub composer_context: &'static str,
    pub composer_steer: &'static str,
    pub composer_follow_up: &'static str,
    pub composer_queue: &'static str,
    pub composer_stop: &'static str,
    pub composer_send: &'static str,
    pub composer_start_and_send: &'static str,
    pub composer_hint_enter: &'static str,
    pub composer_hint_cmd_enter: &'static str,
    pub composer_starting_session: &'static str,
    pub composer_at_mention_hint: &'static str,
    pub composer_stop_esc: &'static str,
    pub composer_model_thinking_tag: &'static str,

    // Permission modes
    pub mode_ask: &'static str,
    pub mode_ask_desc: &'static str,
    pub mode_auto_edit: &'static str,
    pub mode_auto_edit_desc: &'static str,
    pub mode_read_only: &'static str,
    pub mode_read_only_desc: &'static str,
    pub mode_full_auto: &'static str,
    pub mode_full_auto_desc: &'static str,

    // Thinking levels
    pub think_off: &'static str,
    pub think_minimal: &'static str,
    pub think_low: &'static str,
    pub think_medium: &'static str,
    pub think_high: &'static str,
    pub think_xhigh: &'static str,

    // Conversation
    pub conv_welcome_title: &'static str,
    pub conv_welcome_subtitle: &'static str,
    pub conv_open_project_cta: &'static str,
    pub conv_open_project_desc: &'static str,
    pub conv_setup_needed_title: &'static str,
    pub conv_setup_no_harness: &'static str,
    pub conv_setup_no_provider: &'static str,
    pub conv_open_harness_settings: &'static str,
    pub conv_open_provider_settings: &'static str,
    pub conv_card_pi_desc: &'static str,
    pub conv_card_dsh_desc: &'static str,
    pub conv_card_acp_desc: &'static str,
    pub conv_detected_locally: &'static str,
    pub conv_not_installed: &'static str,
    pub conv_session_ready: &'static str,
    pub conv_you: &'static str,
    pub conv_assistant: &'static str,
    pub conv_streaming: &'static str,
    pub conv_thinking: &'static str,
    pub conv_compacting: &'static str,
    pub conv_compacted: &'static str,
    pub conv_copy_markdown: &'static str,
    pub conv_edit_resend: &'static str,
    pub conv_fork: &'static str,
    pub conv_tool_pending: &'static str,
    pub conv_tool_running: &'static str,
    pub conv_tool_approval: &'static str,
    pub conv_tool_done: &'static str,
    pub conv_tool_failed: &'static str,
    pub conv_tool_cancelled: &'static str,
    pub conv_tool_input_label: &'static str,
    pub conv_tool_output_label: &'static str,
    pub conv_inspect_diff: &'static str,
    pub conv_subagent_prefix: &'static str,
    pub conv_subagent_running: &'static str,
    pub conv_subagent_completed: &'static str,
    pub conv_subagent_failed: &'static str,
    pub conv_subagent_cancelled: &'static str,
    pub conv_sandbox_none: &'static str,
    pub conv_sandbox_readonly: &'static str,
    pub conv_sandbox_workspace: &'static str,
    pub conv_sandbox_full: &'static str,
    pub conv_sandbox_custom: &'static str,
    pub conv_sandbox_writable: &'static str,
    pub conv_sandbox_blocked: &'static str,
    pub conv_error_cta_provider: &'static str,
    pub conv_error_cta_model: &'static str,
    pub conv_error_cta_compact: &'static str,
    pub conv_error_cta_harness: &'static str,
    pub conv_image_attachment: &'static str,

    // Approvals
    pub approval_inbox_title: &'static str,
    pub approval_shortcuts_hint: &'static str,
    pub approval_all_caught_up: &'static str,
    pub approval_empty_desc: &'static str,
    pub approval_recent_decisions: &'static str,
    pub approval_kind_tool: &'static str,
    pub approval_kind_file: &'static str,
    pub approval_kind_shell: &'static str,
    pub approval_kind_confirm: &'static str,
    pub approval_kind_select: &'static str,
    pub approval_kind_input: &'static str,
    pub approval_approve: &'static str,
    pub approval_approve_always: &'static str,
    pub approval_deny: &'static str,
    pub approval_cancel: &'static str,
    pub approval_reply: &'static str,
    pub approval_deny_with_note: &'static str,
    pub approval_reply_placeholder: &'static str,
    pub approval_review_in_inbox: &'static str,
    pub approval_resolved_approved: &'static str,
    pub approval_resolved_approved_always: &'static str,
    pub approval_resolved_denied: &'static str,
    pub approval_resolved_replied: &'static str,
    pub approval_resolved_cancelled: &'static str,
    pub approval_pending_banner: &'static str,

    // Inspector
    pub inspector_tab_diff: &'static str,
    pub inspector_tab_context: &'static str,
    pub inspector_tab_approvals: &'static str,
    pub inspector_tab_terminal: &'static str,
    pub inspector_surface_diff: &'static str,
    pub inspector_surface_files: &'static str,
    pub inspector_surface_preview: &'static str,
    pub inspector_diff_split: &'static str,
    pub inspector_diff_unified: &'static str,
    pub inspector_clean_tree: &'static str,
    pub inspector_clean_tree_desc: &'static str,
    pub inspector_files_search: &'static str,
    pub inspector_files_empty: &'static str,
    pub inspector_preview_empty: &'static str,
    pub inspector_preview_empty_desc: &'static str,
    pub inspector_preview_truncated: &'static str,
    pub inspector_preview_attach: &'static str,
    pub inspector_preview_attached_toast: &'static str,
    pub inspector_context_empty: &'static str,
    pub inspector_context_title: &'static str,
    pub inspector_tokens_suffix: &'static str,
    pub inspector_compact_btn: &'static str,
    pub inspector_ctx_system: &'static str,
    pub inspector_ctx_history: &'static str,
    pub inspector_ctx_tools: &'static str,
    pub inspector_ctx_images: &'static str,
    pub inspector_ctx_remaining: &'static str,
    pub inspector_ctx_cache_hit: &'static str,
    pub inspector_tree_title: &'static str,
    pub inspector_tree_load: &'static str,
    pub inspector_tree_empty_supported: &'static str,
    pub inspector_tree_empty_unsupported: &'static str,

    // Terminal
    pub term_copy_output: &'static str,
    pub term_clear: &'static str,
    pub term_sync_cwd: &'static str,
    pub term_restart: &'static str,
    pub term_focused_hint: &'static str,
    pub term_unfocused_hint: &'static str,
    pub term_live: &'static str,
    pub term_exited: &'static str,
    pub term_copied_notice: &'static str,
    pub term_pty_start_error: &'static str,

    // Settings modal
    pub settings_title: &'static str,
    pub settings_tab_general: &'static str,
    pub settings_tab_providers: &'static str,
    pub settings_tab_harnesses: &'static str,
    pub settings_tab_bridge: &'static str,
    pub settings_language_label: &'static str,
    pub settings_language_desc: &'static str,
    pub settings_lang_auto: &'static str,
    pub settings_lang_zh: &'static str,
    pub settings_lang_en: &'static str,
    pub settings_theme_label: &'static str,
    pub settings_theme_desc: &'static str,
    pub settings_theme_system: &'static str,
    pub settings_theme_light: &'static str,
    pub settings_theme_dark: &'static str,
    pub settings_send_key_label: &'static str,
    pub settings_send_key_desc: &'static str,
    pub settings_send_enter: &'static str,
    pub settings_send_cmd_enter: &'static str,
    pub settings_approval_label: &'static str,
    pub settings_approval_desc: &'static str,
    pub settings_providers_heading: &'static str,
    pub settings_providers_empty: &'static str,
    pub settings_provider_configured: &'static str,
    pub settings_provider_not_configured: &'static str,
    pub settings_provider_api_key: &'static str,
    pub settings_provider_api_key_placeholder: &'static str,
    pub settings_provider_base_url: &'static str,
    pub settings_provider_base_url_placeholder: &'static str,
    pub settings_provider_clear_key: &'static str,
    pub settings_default_models_heading: &'static str,
    pub settings_select_default_model: &'static str,
    pub settings_favorite_models_heading: &'static str,
    pub settings_no_favorite_models: &'static str,
    pub settings_harnesses_heading: &'static str,
    pub settings_harnesses_rescan: &'static str,
    pub settings_harness_command: &'static str,
    pub settings_harness_args: &'static str,
    pub settings_harness_args_placeholder: &'static str,
    pub settings_harness_test: &'static str,
    pub settings_harness_test_empty_cmd: &'static str,
    pub settings_harness_available: &'static str,
    pub settings_harness_unavailable: &'static str,
    pub settings_bridge_heading: &'static str,
    pub settings_bridge_desc: &'static str,
    pub settings_bridge_unavailable: &'static str,
    pub settings_bridge_copy_env: &'static str,
    pub settings_shortcuts_heading: &'static str,

    // Command palette
    pub palette_placeholder: &'static str,
    pub palette_footer_hint: &'static str,
    pub palette_footer_brand: &'static str,
    pub palette_cat_sessions: &'static str,
    pub palette_cat_navigation: &'static str,
    pub palette_cat_inspector: &'static str,
    pub palette_cat_workspace: &'static str,
    pub palette_cat_appearance: &'static str,
    pub palette_open_settings: &'static str,
    pub palette_open_settings_sub: &'static str,
    pub palette_switch_model: &'static str,
    pub palette_switch_model_sub: &'static str,
    pub palette_add_workspace: &'static str,
    pub palette_add_workspace_sub: &'static str,
    pub palette_close_session: &'static str,
    pub palette_close_session_sub: &'static str,
    pub palette_focus_composer: &'static str,
    pub palette_focus_composer_sub: &'static str,
    pub palette_switch_zh: &'static str,
    pub palette_switch_en: &'static str,
    pub palette_toggle_sidebar: &'static str,
    pub palette_toggle_sidebar_sub: &'static str,
    pub palette_toggle_inspector: &'static str,
    pub palette_toggle_inspector_sub: &'static str,
    pub palette_open_diff: &'static str,
    pub palette_open_diff_sub: &'static str,
    pub palette_open_context: &'static str,
    pub palette_open_context_sub: &'static str,
    pub palette_open_approvals: &'static str,
    pub palette_open_approvals_sub: &'static str,
    pub palette_open_terminal: &'static str,
    pub palette_open_terminal_sub: &'static str,
    pub palette_compact: &'static str,
    pub palette_compact_sub: &'static str,
    pub palette_abort: &'static str,
    pub palette_abort_sub: &'static str,
    pub palette_refresh_diff: &'static str,
    pub palette_refresh_diff_sub: &'static str,
    pub palette_refresh_harnesses: &'static str,
    pub palette_refresh_harnesses_sub: &'static str,
    pub palette_toggle_theme: &'static str,
    pub palette_toggle_theme_sub: &'static str,

    // Runtime toast notifications
    pub toast_provider_update_failed: &'static str,
    pub toast_provider_task_failed: &'static str,
    pub toast_no_workspace_diff: &'static str,
    pub toast_acp_install_hint: &'static str,
    pub toast_harness_install_hint: &'static str,
    pub toast_rename_sync_failed: &'static str,
    pub toast_resume_failed: &'static str,
    pub toast_session_disconnected: &'static str,
    pub toast_prompt_failed: &'static str,
    pub toast_abort_failed: &'static str,
    pub toast_approval_session_inactive: &'static str,
    pub toast_approval_deliver_failed: &'static str,
    pub toast_model_switch_rejected: &'static str,
    pub toast_thinking_unsupported: &'static str,
    pub toast_approval_mode_unsupported: &'static str,
    pub toast_approval_mode_failed: &'static str,
    pub toast_compact_failed: &'static str,
    pub toast_fork_succeeded: &'static str,
    pub toast_fork_failed: &'static str,
    pub toast_tree_load_failed: &'static str,
    pub toast_workspace_missing: &'static str,
    pub toast_file_no_workspace: &'static str,
    pub toast_file_preview_failed: &'static str,
    pub toast_external_open_failed: &'static str,
    pub toast_external_blocked: &'static str,
}

/// Complete Simplified Chinese UI copy table.
pub const ZH_CN: LocaleTable = LocaleTable {
    locale: ResolvedLocale::ZhCn,
    menu: MenuStrings {
        app_name: "AmazMe",
        settings: "设置…",
        quit: "退出 AmazMe",
        file: "文件",
        new_session: "新建会话",
        open_workspace: "打开项目文件夹…",
        close_session: "关闭当前会话",
        edit: "编辑",
        undo: "撤销",
        redo: "重做",
        cut: "剪切",
        copy: "复制",
        paste: "粘贴",
        select_all: "全选",
        view: "视图",
        command_palette: "命令面板…",
        toggle_sidebar: "切换侧边栏",
        toggle_inspector: "切换检查器面板",
        focus_terminal: "聚焦终端",
        focus_input: "聚焦输入框",
        switch_model: "切换模型…",
        cycle_permission_mode: "切换权限模式",
        toggle_theme: "切换浅色/深色主题",
    },

    common_save: "保存",
    common_cancel: "取消",
    common_close: "关闭",
    common_copy: "复制",
    common_copied: "已复制到剪贴板",
    common_refresh: "刷新",
    common_clear: "清除",
    common_edit: "编辑",
    common_delete: "删除",
    common_retry: "重试",
    common_search: "搜索",
    common_confirm: "确认",
    common_enabled: "已启用",
    common_disabled: "已禁用",

    titlebar_inbox: "审批",
    titlebar_command: "命令",
    status_local_folder: "本地目录",
    status_sessions: "个会话",
    status_pending: "项待审批",

    sidebar_workspaces: "工作区",
    sidebar_add_workspace: "项目",
    sidebar_open_folder_prompt: "选择项目文件夹",
    sidebar_no_workspace: "尚未添加项目文件夹",
    sidebar_new_session_prefix: "新建 ",
    sidebar_new_session_suffix: " 会话",
    sidebar_sessions: "会话",
    sidebar_pinned: "置顶",
    sidebar_other_sessions: "未归属工作区",
    sidebar_no_sessions: "暂无活跃会话，点击上方按钮或直接输入开始。",
    sidebar_history: "历史会话",
    sidebar_no_history: "暂无可恢复的本机历史会话",
    sidebar_rename_placeholder: "输入会话名称…",
    sidebar_confirm_close: "确认关闭?",
    sidebar_settings: "设置",
    sidebar_show_less: "收起",
    sidebar_new_engine_label: "新建会话默认引擎",
    sidebar_history_search_placeholder: "搜索历史会话…",
    sidebar_history_filter_main: "仅主会话",
    sidebar_history_filter_all: "全部",
    sidebar_history_no_match: "没有匹配的历史会话",
    sidebar_history_resuming: "正在恢复…",
    sidebar_action_pin: "置顶会话",
    sidebar_action_unpin: "取消置顶",
    sidebar_action_rename: "重命名",
    sidebar_action_close: "关闭会话",
    sidebar_action_confirm_close: "确认关闭会话",
    sidebar_subagent_badge: "子代理",

    composer_placeholder_enter: "输入消息，@ 引用文件…（Enter 发送，Shift+Enter 换行）",
    composer_placeholder_cmd_enter: "输入消息，@ 引用文件…（⌘Enter 发送，Enter 换行）",
    composer_attach_file: "附加文件",
    composer_attach_active_file: "附加当前预览文件",
    composer_no_files_found: "未找到匹配文件",
    composer_model_default: "默认模型",
    composer_model_search: "搜索模型或供应商…",
    composer_model_favorites: "收藏",
    composer_model_recent: "最近使用",
    composer_model_all: "全部模型",
    composer_model_empty: "暂无可选模型，请在设置中配置供应商",
    composer_provider_default: "默认",
    composer_thinking_prefix: "思考",
    composer_thinking_title: "思考深度",
    composer_permission_title: "权限模式",
    composer_permission_full_auto_warn: "完全自动模式将自动执行工具与命令，请谨慎使用",
    composer_context: "上下文",
    composer_steer: "引导",
    composer_follow_up: "追加",
    composer_queue: "排队",
    composer_stop: "停止",
    composer_send: "发送",
    composer_start_and_send: "启动并发送",
    composer_hint_enter: "⏎ 发送 · ⇧⏎ 换行",
    composer_hint_cmd_enter: "⌘⏎ 发送 · ⏎ 换行",
    composer_starting_session: "正在启动会话并排队发送…",
    composer_at_mention_hint: "↑↓ 选择 · Enter / Tab 插入附件（不发送）· Esc 关闭",
    composer_stop_esc: "停止 (Esc)",
    composer_model_thinking_tag: "支持思考",

    mode_ask: "逐项确认",
    mode_ask_desc: "写文件与执行命令前请求批准",
    mode_auto_edit: "自动编辑",
    mode_auto_edit_desc: "自动应用文件修改，命令仍需确认",
    mode_read_only: "只读模式",
    mode_read_only_desc: "仅允许浏览与分析，禁止写入",
    mode_full_auto: "完全自动",
    mode_full_auto_desc: "高风险：自动批准所有工具操作",

    think_off: "关闭",
    think_minimal: "极简",
    think_low: "低",
    think_medium: "中",
    think_high: "高",
    think_xhigh: "极高",

    conv_welcome_title: "AmazMe 驾驶舱",
    conv_welcome_subtitle: "多引擎原生桌面编程工作台 · 上下文透明可控 · 多会话并行协作",
    conv_open_project_cta: "打开项目文件夹",
    conv_open_project_desc: "选择一个本地代码仓库开始多引擎协同编程",
    conv_setup_needed_title: "开始前的快速配置",
    conv_setup_no_harness: "尚未检测到可用的本地编码引擎，请配置引擎路径或安装 Pi / DSH。",
    conv_setup_no_provider: "尚未检测到已配置的模型供应商密钥，请前往设置添加 API Key。",
    conv_open_harness_settings: "配置驱动引擎",
    conv_open_provider_settings: "配置供应商密钥",
    conv_card_pi_desc: "交互式代码助手 · 分支探索与实时引导",
    conv_card_dsh_desc: "沙箱审计执行 · 流式安全护栏",
    conv_card_acp_desc: "标准智能体接入 · 多工具协同",
    conv_detected_locally: "已就绪",
    conv_not_installed: "未检测到",
    conv_session_ready: "会话已就绪。在下方输入指令，或输入 @ 引用工作区文件。",
    conv_you: "我",
    conv_assistant: "助手",
    conv_streaming: "生成中",
    conv_thinking: "思考过程",
    conv_compacting: "正在压缩对话上下文…",
    conv_compacted: "已压缩上下文",
    conv_copy_markdown: "复制",
    conv_edit_resend: "编辑重发",
    conv_fork: "分叉",
    conv_tool_pending: "等待中",
    conv_tool_running: "运行中",
    conv_tool_approval: "待审批",
    conv_tool_done: "完成",
    conv_tool_failed: "失败",
    conv_tool_cancelled: "已取消",
    conv_tool_input_label: "参数",
    conv_tool_output_label: "输出",
    conv_inspect_diff: "查看变更",
    conv_subagent_prefix: "子智能体",
    conv_subagent_running: "运行中",
    conv_subagent_completed: "已完成",
    conv_subagent_failed: "失败",
    conv_subagent_cancelled: "已取消",
    conv_sandbox_none: "无沙箱",
    conv_sandbox_readonly: "沙箱 · 只读",
    conv_sandbox_workspace: "沙箱 · 工作区可写",
    conv_sandbox_full: "沙箱 · 完全隔离",
    conv_sandbox_custom: "沙箱 · 自定义策略",
    conv_sandbox_writable: "可写路径",
    conv_sandbox_blocked: "已拦截路径",
    conv_error_cta_provider: "打开供应商设置",
    conv_error_cta_model: "切换模型",
    conv_error_cta_compact: "压缩上下文",
    conv_error_cta_harness: "配置驱动引擎",
    conv_image_attachment: "图片",

    approval_inbox_title: "全局审批收件箱",
    approval_shortcuts_hint: "⌘⏎ 批准 · ⌘⌫ 拒绝",
    approval_all_caught_up: "全部已处理",
    approval_empty_desc: "所有并行会话的待审批请求都会汇总在此处。",
    approval_recent_decisions: "最近处理记录",
    approval_kind_tool: "工具调用",
    approval_kind_file: "文件写入",
    approval_kind_shell: "终端命令",
    approval_kind_confirm: "操作确认",
    approval_kind_select: "选择选项",
    approval_kind_input: "需要输入",
    approval_approve: "批准",
    approval_approve_always: "本会话始终批准",
    approval_deny: "拒绝",
    approval_cancel: "取消",
    approval_reply: "提交回复",
    approval_deny_with_note: "附说明拒绝",
    approval_reply_placeholder: "输入回复或拒绝原因…",
    approval_review_in_inbox: "前往审批",
    approval_resolved_approved: "已批准",
    approval_resolved_approved_always: "已始终批准",
    approval_resolved_denied: "已拒绝",
    approval_resolved_replied: "已回复",
    approval_resolved_cancelled: "已取消",
    approval_pending_banner: "当前会话有待审批操作",

    inspector_tab_diff: "变更与文件",
    inspector_tab_context: "上下文",
    inspector_tab_approvals: "审批",
    inspector_tab_terminal: "终端",
    inspector_surface_diff: "变更",
    inspector_surface_files: "文件",
    inspector_surface_preview: "预览",
    inspector_diff_split: "并排",
    inspector_diff_unified: "单栏",
    inspector_clean_tree: "工作区暂无未提交变更",
    inspector_clean_tree_desc: "修改文件或智能体生成补丁后将在此展示。",
    inspector_files_search: "过滤工作区文件…",
    inspector_files_empty: "未找到文件，请先选择工作区或点击刷新。",
    inspector_preview_empty: "未打开文件预览",
    inspector_preview_empty_desc: "在“文件”或“变更”列表中点击任意文件即可预览。",
    inspector_preview_truncated: "文件较长，仅展示前段内容。",
    inspector_preview_attach: "附加到对话",
    inspector_preview_attached_toast: "已附加到对话",
    inspector_context_empty: "选择或启动一个会话即可查看实时上下文用量与分支树。",
    inspector_context_title: "上下文窗口",
    inspector_tokens_suffix: "tokens",
    inspector_compact_btn: "压缩",
    inspector_ctx_system: "系统提示",
    inspector_ctx_history: "对话历史",
    inspector_ctx_tools: "工具输出",
    inspector_ctx_images: "图像内容",
    inspector_ctx_remaining: "剩余可用",
    inspector_ctx_cache_hit: "缓存命中率",
    inspector_tree_title: "会话分支树",
    inspector_tree_load: "加载分支",
    inspector_tree_empty_supported: "尚未加载分支节点，点击“加载分支”查看历史路径。",
    inspector_tree_empty_unsupported: "当前引擎不支持分支树浏览。",

    term_copy_output: "复制输出",
    term_clear: "清屏",
    term_sync_cwd: "同步目录",
    term_restart: "重启",
    term_focused_hint: "终端已聚焦 · 支持中文输入 · Ctrl+C 中断 · ⌘V 粘贴",
    term_unfocused_hint: "点击终端区域开始输入",
    term_live: "运行中",
    term_exited: "已退出",
    term_copied_notice: "已复制终端可见输出",
    term_pty_start_error: "启动内置终端失败",

    settings_title: "设置",
    settings_tab_general: "通用",
    settings_tab_providers: "供应商与模型",
    settings_tab_harnesses: "驱动引擎",
    settings_tab_bridge: "桥接与快捷键",
    settings_language_label: "界面语言",
    settings_language_desc: "切换后立即生效，无需重启应用",
    settings_lang_auto: "跟随系统",
    settings_lang_zh: "简体中文",
    settings_lang_en: "English",
    settings_theme_label: "外观主题",
    settings_theme_desc: "可随时切回跟随系统外观",
    settings_theme_system: "跟随系统",
    settings_theme_light: "浅色",
    settings_theme_dark: "深色",
    settings_send_key_label: "发送快捷键",
    settings_send_key_desc: "选择输入框提交消息的按键习惯",
    settings_send_enter: "Enter 发送",
    settings_send_cmd_enter: "⌘Enter 发送",
    settings_approval_label: "默认权限模式",
    settings_approval_desc: "新建会话时默认采用的审批策略",
    settings_providers_heading: "模型供应商",
    settings_providers_empty: "尚未扫描到供应商配置，点击刷新重新加载。",
    settings_provider_configured: "已配置",
    settings_provider_not_configured: "未配置",
    settings_provider_api_key: "API 密钥",
    settings_provider_api_key_placeholder: "输入新的 API Key（保存后不回显明文）",
    settings_provider_base_url: "自定义 Base URL",
    settings_provider_base_url_placeholder: "留空使用默认接口地址",
    settings_provider_clear_key: "清除密钥",
    settings_default_models_heading: "各引擎默认模型",
    settings_select_default_model: "选择默认模型",
    settings_favorite_models_heading: "已收藏模型",
    settings_no_favorite_models: "在输入框模型选择器中点击星标即可收藏常用模型。",
    settings_harnesses_heading: "本地驱动引擎",
    settings_harnesses_rescan: "重新探测",
    settings_harness_command: "可执行文件路径",
    settings_harness_args: "附加启动参数",
    settings_harness_args_placeholder: "按空格分隔，例如 --verbose",
    settings_harness_test: "测试连通性",
    settings_harness_test_empty_cmd: "请先填写可执行文件路径，或确保本机已安装默认引擎",
    settings_harness_available: "可用",
    settings_harness_unavailable: "不可用",
    settings_bridge_heading: "本机桥接服务",
    settings_bridge_desc: "可在外部终端中导出以下环境变量，使用 amazme-ctl 联动驾驶舱：",
    settings_bridge_unavailable: "当前未启用本机桥接服务",
    settings_bridge_copy_env: "复制环境变量命令",
    settings_shortcuts_heading: "快捷键速查",

    palette_placeholder: "输入命令、引擎或会话名称…",
    palette_footer_hint: "↑↓ 选择 · Enter 执行 · Esc 关闭",
    palette_footer_brand: "命令面板",
    palette_cat_sessions: "会话",
    palette_cat_navigation: "导航",
    palette_cat_inspector: "检查器",
    palette_cat_workspace: "工作区",
    palette_cat_appearance: "外观与设置",
    palette_open_settings: "打开设置",
    palette_open_settings_sub: "配置语言、主题、模型供应商与本地引擎",
    palette_switch_model: "切换模型",
    palette_switch_model_sub: "打开可搜索的模型选择器",
    palette_add_workspace: "打开项目文件夹…",
    palette_add_workspace_sub: "通过系统文件夹选择器添加工作区",
    palette_close_session: "关闭当前会话",
    palette_close_session_sub: "结束并移除当前活跃会话",
    palette_focus_composer: "聚焦输入框",
    palette_focus_composer_sub: "将键盘焦点移至消息输入区",
    palette_switch_zh: "切换语言为简体中文",
    palette_switch_en: "Switch Language to English",
    palette_toggle_sidebar: "切换左侧边栏",
    palette_toggle_sidebar_sub: "显示或隐藏工作区与会话列表",
    palette_toggle_inspector: "切换右侧检查器",
    palette_toggle_inspector_sub: "显示或隐藏变更、上下文、审批与终端面板",
    palette_open_diff: "检查器：变更与文件",
    palette_open_diff_sub: "查看 Git 变更并浏览工作区文件",
    palette_open_context: "检查器：上下文与分支树",
    palette_open_context_sub: "查看上下文窗口占比与会话分支",
    palette_open_approvals: "检查器：全局审批收件箱",
    palette_open_approvals_sub: "集中处理所有会话的待审批项",
    palette_open_terminal: "检查器：内置终端",
    palette_open_terminal_sub: "聚焦原生终端窗口",
    palette_compact: "压缩当前会话上下文",
    palette_compact_sub: "总结历史对话以释放上下文空间",
    palette_abort: "中止当前生成",
    palette_abort_sub: "停止当前正在进行的回复或工具执行",
    palette_refresh_diff: "刷新工作区变更",
    palette_refresh_diff_sub: "重新扫描当前仓库的 Git 变更",
    palette_refresh_harnesses: "重新探测本地引擎",
    palette_refresh_harnesses_sub: "刷新本地已安装的编码引擎状态",
    palette_toggle_theme: "切换浅色 / 深色主题",
    palette_toggle_theme_sub: "立即切换明暗外观",

    toast_provider_update_failed: "更新供应商配置失败",
    toast_provider_task_failed: "供应商配置任务执行失败",
    toast_no_workspace_diff: "当前没有活跃工作区，无法查看 Git 变更",
    toast_acp_install_hint: "请安装 ACP 智能体（如 gemini、opencode、claude-agent-acp、codex-acp）或在设置中配置自定义引擎。",
    toast_harness_install_hint: "请安装对应命令行工具，或在设置中配置自定义可执行文件路径。",
    toast_rename_sync_failed: "已在本地重命名会话（同步至引擎失败）",
    toast_resume_failed: "无法恢复历史会话",
    toast_session_disconnected: "该会话未连接到活跃驱动引擎",
    toast_prompt_failed: "发送提示词失败",
    toast_abort_failed: "中止当前执行失败",
    toast_approval_session_inactive: "该审批项所属的会话已关闭或不再活跃",
    toast_approval_deliver_failed: "提交审批结果失败",
    toast_model_switch_rejected: "驱动引擎拒绝切换该模型",
    toast_thinking_unsupported: "当前驱动引擎不支持调整思考深度",
    toast_approval_mode_unsupported: "当前驱动引擎不支持切换权限模式",
    toast_approval_mode_failed: "更新权限模式失败",
    toast_compact_failed: "压缩上下文失败",
    toast_fork_succeeded: "已从当前节点分叉出新会话分支",
    toast_fork_failed: "当前会话无法执行分叉",
    toast_tree_load_failed: "加载会话分支树失败",
    toast_workspace_missing: "工作区目录不存在",
    toast_file_no_workspace: "请先选择工作区后再打开文件",
    toast_file_preview_failed: "无法预览该文件",
    toast_external_open_failed: "打开外部目标失败",
    toast_external_blocked: "已拦截不安全的外部链接或路径",
};

/// Complete English UI copy table.
pub const EN_US: LocaleTable = LocaleTable {
    locale: ResolvedLocale::EnUs,
    menu: MenuStrings {
        app_name: "AmazMe",
        settings: "Settings…",
        quit: "Quit AmazMe",
        file: "File",
        new_session: "New Session",
        open_workspace: "Open Project Folder…",
        close_session: "Close Session",
        edit: "Edit",
        undo: "Undo",
        redo: "Redo",
        cut: "Cut",
        copy: "Copy",
        paste: "Paste",
        select_all: "Select All",
        view: "View",
        command_palette: "Command Palette…",
        toggle_sidebar: "Toggle Sidebar",
        toggle_inspector: "Toggle Inspector",
        focus_terminal: "Focus Terminal",
        focus_input: "Focus Input",
        switch_model: "Switch Model…",
        cycle_permission_mode: "Cycle Permission Mode",
        toggle_theme: "Toggle Light / Dark Theme",
    },

    common_save: "Save",
    common_cancel: "Cancel",
    common_close: "Close",
    common_copy: "Copy",
    common_copied: "Copied to clipboard",
    common_refresh: "Refresh",
    common_clear: "Clear",
    common_edit: "Edit",
    common_delete: "Delete",
    common_retry: "Retry",
    common_search: "Search",
    common_confirm: "Confirm",
    common_enabled: "Enabled",
    common_disabled: "Disabled",

    titlebar_inbox: "Inbox",
    titlebar_command: "Command",
    status_local_folder: "Local folder",
    status_sessions: "sessions",
    status_pending: "pending",

    sidebar_workspaces: "WORKSPACES",
    sidebar_add_workspace: "Project",
    sidebar_open_folder_prompt: "Select Project Folder",
    sidebar_no_workspace: "No project folder added yet",
    sidebar_new_session_prefix: "New ",
    sidebar_new_session_suffix: " Session",
    sidebar_sessions: "SESSIONS",
    sidebar_pinned: "PINNED",
    sidebar_other_sessions: "Other Sessions",
    sidebar_no_sessions: "No active sessions. Launch one above or start typing.",
    sidebar_history: "HISTORY",
    sidebar_no_history: "No recent local sessions to resume",
    sidebar_rename_placeholder: "Session name…",
    sidebar_confirm_close: "Close?",
    sidebar_settings: "Settings",
    sidebar_show_less: "Show less",
    sidebar_new_engine_label: "New session engine",
    sidebar_history_search_placeholder: "Search history…",
    sidebar_history_filter_main: "Main only",
    sidebar_history_filter_all: "All",
    sidebar_history_no_match: "No matching historical sessions",
    sidebar_history_resuming: "Resuming…",
    sidebar_action_pin: "Pin session",
    sidebar_action_unpin: "Unpin session",
    sidebar_action_rename: "Rename",
    sidebar_action_close: "Close session",
    sidebar_action_confirm_close: "Confirm close",
    sidebar_subagent_badge: "Subagent",

    composer_placeholder_enter: "Ask anything, type @ to reference files… (Enter to send, Shift+Enter newline)",
    composer_placeholder_cmd_enter: "Ask anything, type @ to reference files… (⌘Enter to send, Enter newline)",
    composer_attach_file: "Attach file",
    composer_attach_active_file: "Attach previewed file",
    composer_no_files_found: "No matching files",
    composer_model_default: "Default model",
    composer_model_search: "Search models or providers…",
    composer_model_favorites: "Favorites",
    composer_model_recent: "Recent",
    composer_model_all: "All Models",
    composer_model_empty: "No models available. Configure a provider in Settings.",
    composer_provider_default: "default",
    composer_thinking_prefix: "Think",
    composer_thinking_title: "Reasoning Effort",
    composer_permission_title: "Permission Mode",
    composer_permission_full_auto_warn: "Full Auto executes tools and commands without confirmation",
    composer_context: "Context",
    composer_steer: "Steer",
    composer_follow_up: "Follow-Up",
    composer_queue: "Queue",
    composer_stop: "Stop",
    composer_send: "Send",
    composer_start_and_send: "Start & Send",
    composer_hint_enter: "⏎ Send · ⇧⏎ Newline",
    composer_hint_cmd_enter: "⌘⏎ Send · ⏎ Newline",
    composer_starting_session: "Starting session and queueing prompt…",
    composer_at_mention_hint: "↑↓ Navigate · Enter / Tab Attach (won't send) · Esc Close",
    composer_stop_esc: "Stop (Esc)",
    composer_model_thinking_tag: "Thinking",

    mode_ask: "Ask",
    mode_ask_desc: "Ask before writing files or running commands",
    mode_auto_edit: "Auto-Edit",
    mode_auto_edit_desc: "Auto-apply file edits; confirm shell commands",
    mode_read_only: "Read-Only",
    mode_read_only_desc: "Inspect and analyze only; block modifications",
    mode_full_auto: "Full Auto",
    mode_full_auto_desc: "High risk: auto-approve all tool actions",

    think_off: "Off",
    think_minimal: "Min",
    think_low: "Low",
    think_medium: "Med",
    think_high: "High",
    think_xhigh: "XHigh",

    conv_welcome_title: "AmazMe Cockpit",
    conv_welcome_subtitle: "Native multi-agent coding workbench · Transparent context · Parallel sessions",
    conv_open_project_cta: "Open Project Folder",
    conv_open_project_desc: "Choose a local repository to start coding with your agents",
    conv_setup_needed_title: "Quick Setup",
    conv_setup_no_harness: "No local coding harness detected yet. Configure a binary path or install Pi / DSH.",
    conv_setup_no_provider: "No configured model provider credentials found yet. Add an API key in Settings.",
    conv_open_harness_settings: "Configure Harnesses",
    conv_open_provider_settings: "Configure Providers",
    conv_card_pi_desc: "Interactive coding agent with branching and live steering",
    conv_card_dsh_desc: "Sandboxed execution with audit guardrails",
    conv_card_acp_desc: "Standard coding agent integration",
    conv_detected_locally: "Ready",
    conv_not_installed: "Not found",
    conv_session_ready: "Session ready. Type a prompt below, or type @ to attach workspace files.",
    conv_you: "You",
    conv_assistant: "Assistant",
    conv_streaming: "Streaming",
    conv_thinking: "Thinking",
    conv_compacting: "Compacting conversation context…",
    conv_compacted: "Compacted",
    conv_copy_markdown: "Copy",
    conv_edit_resend: "Edit & Resend",
    conv_fork: "Fork",
    conv_tool_pending: "Pending",
    conv_tool_running: "Running",
    conv_tool_approval: "Approval",
    conv_tool_done: "Done",
    conv_tool_failed: "Failed",
    conv_tool_cancelled: "Cancelled",
    conv_tool_input_label: "Input",
    conv_tool_output_label: "Output",
    conv_inspect_diff: "Inspect Diff",
    conv_subagent_prefix: "Subagent",
    conv_subagent_running: "Running",
    conv_subagent_completed: "Completed",
    conv_subagent_failed: "Failed",
    conv_subagent_cancelled: "Cancelled",
    conv_sandbox_none: "Unsandboxed",
    conv_sandbox_readonly: "Sandbox · Read-Only",
    conv_sandbox_workspace: "Sandbox · Workspace-Write",
    conv_sandbox_full: "Sandbox · Full Isolation",
    conv_sandbox_custom: "Sandbox · Policy",
    conv_sandbox_writable: "Writable roots",
    conv_sandbox_blocked: "Blocked paths",
    conv_error_cta_provider: "Open Provider Settings",
    conv_error_cta_model: "Switch Model",
    conv_error_cta_compact: "Compact Context",
    conv_error_cta_harness: "Configure Harness",
    conv_image_attachment: "Image",

    approval_inbox_title: "Global Approval Inbox",
    approval_shortcuts_hint: "⌘⏎ Approve · ⌘⌫ Deny",
    approval_all_caught_up: "All caught up",
    approval_empty_desc: "Pending approvals across all active sessions appear here.",
    approval_recent_decisions: "RECENT DECISIONS",
    approval_kind_tool: "Tool Execution",
    approval_kind_file: "File Write",
    approval_kind_shell: "Shell Command",
    approval_kind_confirm: "Confirm",
    approval_kind_select: "Select Option",
    approval_kind_input: "Input Required",
    approval_approve: "Approve",
    approval_approve_always: "Approve Always",
    approval_deny: "Deny",
    approval_cancel: "Cancel",
    approval_reply: "Reply",
    approval_deny_with_note: "Deny w/ Note",
    approval_reply_placeholder: "Reply or deny reason…",
    approval_review_in_inbox: "Review",
    approval_resolved_approved: "Approved",
    approval_resolved_approved_always: "Approved Always",
    approval_resolved_denied: "Denied",
    approval_resolved_replied: "Replied",
    approval_resolved_cancelled: "Cancelled",
    approval_pending_banner: "Pending approval in this session",

    inspector_tab_diff: "Diff & Files",
    inspector_tab_context: "Context",
    inspector_tab_approvals: "Approvals",
    inspector_tab_terminal: "Terminal",
    inspector_surface_diff: "Diff",
    inspector_surface_files: "Files",
    inspector_surface_preview: "Preview",
    inspector_diff_split: "Split",
    inspector_diff_unified: "Unified",
    inspector_clean_tree: "Working tree clean",
    inspector_clean_tree_desc: "Modified files and agent patches will appear here.",
    inspector_files_search: "Filter workspace files…",
    inspector_files_empty: "No files indexed yet. Select a workspace or refresh.",
    inspector_preview_empty: "No file selected",
    inspector_preview_empty_desc: "Click any file in Files or Diff to preview it here.",
    inspector_preview_truncated: "Preview truncated for display.",
    inspector_preview_attach: "Attach to Chat",
    inspector_preview_attached_toast: "Attached to chat",
    inspector_context_empty: "Select or start a session to inspect its context usage and branch tree.",
    inspector_context_title: "Context Window",
    inspector_tokens_suffix: "tokens",
    inspector_compact_btn: "Compact",
    inspector_ctx_system: "System Prompt",
    inspector_ctx_history: "Conversation History",
    inspector_ctx_tools: "Tool Outputs",
    inspector_ctx_images: "Images",
    inspector_ctx_remaining: "Remaining Window",
    inspector_ctx_cache_hit: "Prompt Cache Hit",
    inspector_tree_title: "Session Branch Tree",
    inspector_tree_load: "Load Tree",
    inspector_tree_empty_supported: "No branch nodes loaded yet. Click Load Tree to inspect branches.",
    inspector_tree_empty_unsupported: "Session branch tree is not supported by this harness.",

    term_copy_output: "Copy Output",
    term_clear: "Clear",
    term_sync_cwd: "Sync CWD",
    term_restart: "Restart",
    term_focused_hint: "Terminal focused · IME ready · Ctrl+C interrupts · ⌘V pastes",
    term_unfocused_hint: "Click terminal surface to type",
    term_live: "Live",
    term_exited: "Exited",
    term_copied_notice: "Copied terminal output",
    term_pty_start_error: "Failed to start embedded PTY",

    settings_title: "Settings",
    settings_tab_general: "General",
    settings_tab_providers: "Providers & Models",
    settings_tab_harnesses: "Harnesses",
    settings_tab_bridge: "Bridge & Shortcuts",
    settings_language_label: "Language",
    settings_language_desc: "Applies immediately across the entire interface",
    settings_lang_auto: "Follow System",
    settings_lang_zh: "简体中文",
    settings_lang_en: "English",
    settings_theme_label: "Appearance",
    settings_theme_desc: "Switch between Light, Dark, or Follow System",
    settings_theme_system: "System",
    settings_theme_light: "Light",
    settings_theme_dark: "Dark",
    settings_send_key_label: "Send Shortcut",
    settings_send_key_desc: "Choose how the prompt composer submits messages",
    settings_send_enter: "Enter to Send",
    settings_send_cmd_enter: "⌘Enter to Send",
    settings_approval_label: "Default Permission Mode",
    settings_approval_desc: "Default approval policy applied to newly created sessions",
    settings_providers_heading: "Model Providers",
    settings_providers_empty: "No provider summaries loaded yet. Click Refresh to scan.",
    settings_provider_configured: "Configured",
    settings_provider_not_configured: "Not Configured",
    settings_provider_api_key: "API Key",
    settings_provider_api_key_placeholder: "Enter new API key (stored securely, never echoed)",
    settings_provider_base_url: "Custom Base URL",
    settings_provider_base_url_placeholder: "Leave blank for provider default",
    settings_provider_clear_key: "Clear Key",
    settings_default_models_heading: "Default Models by Harness",
    settings_select_default_model: "Select default model",
    settings_favorite_models_heading: "Favorite Models",
    settings_no_favorite_models: "Star any model inside the composer model picker to pin it here.",
    settings_harnesses_heading: "Local Harnesses",
    settings_harnesses_rescan: "Rescan",
    settings_harness_command: "Executable Path",
    settings_harness_args: "Extra Launch Args",
    settings_harness_args_placeholder: "Space-separated arguments, e.g. --verbose",
    settings_harness_test: "Test Connection",
    settings_harness_test_empty_cmd: "Enter an executable path or ensure a default binary is installed",
    settings_harness_available: "Available",
    settings_harness_unavailable: "Unavailable",
    settings_bridge_heading: "Local Desktop Bridge",
    settings_bridge_desc: "Export these environment variables in any external shell to drive AmazMe with amazme-ctl:",
    settings_bridge_unavailable: "Local bridge is not active",
    settings_bridge_copy_env: "Copy Export Command",
    settings_shortcuts_heading: "Keyboard Shortcuts",

    palette_placeholder: "Type a command, harness, or session name…",
    palette_footer_hint: "↑↓ Navigate · Enter Execute · Esc Close",
    palette_footer_brand: "Command Palette",
    palette_cat_sessions: "Sessions",
    palette_cat_navigation: "Navigation",
    palette_cat_inspector: "Inspector",
    palette_cat_workspace: "Workspace",
    palette_cat_appearance: "Appearance & Settings",
    palette_open_settings: "Open Settings",
    palette_open_settings_sub: "Configure language, theme, providers, and harnesses",
    palette_switch_model: "Switch Model",
    palette_switch_model_sub: "Open searchable model picker",
    palette_add_workspace: "Open Project Folder…",
    palette_add_workspace_sub: "Add a workspace using the system folder picker",
    palette_close_session: "Close Current Session",
    palette_close_session_sub: "Terminate and remove the active session",
    palette_focus_composer: "Focus Prompt Composer",
    palette_focus_composer_sub: "Move keyboard focus to the message input",
    palette_switch_zh: "切换语言为简体中文",
    palette_switch_en: "Switch Language to English",
    palette_toggle_sidebar: "Toggle Sidebar",
    palette_toggle_sidebar_sub: "Show or hide workspaces and sessions",
    palette_toggle_inspector: "Toggle Right Inspector",
    palette_toggle_inspector_sub: "Show or hide Diff, Context, Approvals, and Terminal",
    palette_open_diff: "Inspector: Diff & Files",
    palette_open_diff_sub: "Review Git changes and browse workspace files",
    palette_open_context: "Inspector: Context & Tree",
    palette_open_context_sub: "Inspect context usage and session branches",
    palette_open_approvals: "Inspector: Approval Inbox",
    palette_open_approvals_sub: "Review pending approvals across all sessions",
    palette_open_terminal: "Inspector: Terminal",
    palette_open_terminal_sub: "Focus the embedded terminal",
    palette_compact: "Compact Session Context",
    palette_compact_sub: "Summarize conversation history to reclaim context tokens",
    palette_abort: "Abort Running Turn",
    palette_abort_sub: "Stop current streaming execution",
    palette_refresh_diff: "Refresh Git Diff",
    palette_refresh_diff_sub: "Re-scan working tree changes",
    palette_refresh_harnesses: "Rescan Local Harnesses",
    palette_refresh_harnesses_sub: "Re-probe local coding agent executables",
    palette_toggle_theme: "Toggle Light / Dark Theme",
    palette_toggle_theme_sub: "Switch cockpit appearance immediately",

    toast_provider_update_failed: "Failed to update provider configuration",
    toast_provider_task_failed: "Provider configuration task failed",
    toast_no_workspace_diff: "No active workspace to inspect Git diff",
    toast_acp_install_hint: "Install an ACP agent (e.g., gemini, opencode, claude-agent-acp, codex-acp) or configure custom harnesses in Settings.",
    toast_harness_install_hint: "Install the CLI binary or configure a custom path in Settings.",
    toast_rename_sync_failed: "Session renamed locally (harness sync failed)",
    toast_resume_failed: "Unable to resume historical session",
    toast_session_disconnected: "Session is not connected to an active harness",
    toast_prompt_failed: "Prompt dispatch failed",
    toast_abort_failed: "Failed to abort active turn",
    toast_approval_session_inactive: "Source session for approval is no longer active",
    toast_approval_deliver_failed: "Failed to deliver approval decision",
    toast_model_switch_rejected: "Model switch rejected by harness",
    toast_thinking_unsupported: "Thinking level change unsupported by harness",
    toast_approval_mode_unsupported: "Permission mode change unsupported by harness",
    toast_approval_mode_failed: "Failed to update permission mode",
    toast_compact_failed: "Context compaction failed",
    toast_fork_succeeded: "Forked session branch",
    toast_fork_failed: "Session fork unavailable",
    toast_tree_load_failed: "Failed to load session tree",
    toast_workspace_missing: "Workspace directory does not exist",
    toast_file_no_workspace: "Cannot open file without an active workspace",
    toast_file_preview_failed: "Unable to preview file",
    toast_external_open_failed: "Failed to open external target",
    toast_external_blocked: "Blocked unsafe external target",
};

/// Return the compile-time verified [`LocaleTable`] for `locale`.
pub fn strings(locale: ResolvedLocale) -> &'static LocaleTable {
    match locale {
        ResolvedLocale::ZhCn => &ZH_CN,
        ResolvedLocale::EnUs => &EN_US,
    }
}

/// Return native desktop menu bar labels for `locale`.
pub fn menu_strings(locale: ResolvedLocale) -> MenuStrings {
    strings(locale).menu
}

/// Read the system locale tag from standard POSIX environment variables, falling back on macOS
/// to `AppleLocale` / `AppleLanguages` (cached once) so Finder-launched `.app` bundles detect
/// Chinese / English properly even when `LANG` is unset.
pub fn detect_system_locale() -> Option<String> {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && trimmed != "C" && trimmed != "POSIX" {
                return Some(trimmed.to_owned());
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        static MACOS_LOCALE: OnceLock<Option<String>> = OnceLock::new();
        MACOS_LOCALE
            .get_or_init(detect_macos_defaults_locale)
            .clone()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
fn detect_macos_defaults_locale() -> Option<String> {
    if let Ok(out) = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLocale"])
        .output()
        && out.status.success()
    {
        let raw = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !raw.is_empty() {
            return Some(raw);
        }
    }
    if let Ok(out) = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let cleaned = line
                .trim()
                .trim_matches(|c| c == '(' || c == ')' || c == ',' || c == '"')
                .trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_owned());
            }
        }
    }
    None
}

/// Resolve a [`LanguagePreference`] against the current system locale.
pub fn resolve_locale(pref: LanguagePreference) -> ResolvedLocale {
    let sys = detect_system_locale();
    pref.resolve(sys.as_deref())
}

/// Localized compact label for a [`ThinkingLevel`].
pub fn thinking_level_label(level: ThinkingLevel, t: &LocaleTable) -> &'static str {
    match level {
        ThinkingLevel::Off => t.think_off,
        ThinkingLevel::Minimal => t.think_minimal,
        ThinkingLevel::Low => t.think_low,
        ThinkingLevel::Medium => t.think_medium,
        ThinkingLevel::High => t.think_high,
        ThinkingLevel::XHigh => t.think_xhigh,
    }
}

/// Localized label and description for an [`ApprovalModePreset`].
pub fn approval_mode_label(
    mode: ApprovalModePreset,
    t: &LocaleTable,
) -> (&'static str, &'static str) {
    match mode {
        ApprovalModePreset::Ask => (t.mode_ask, t.mode_ask_desc),
        ApprovalModePreset::AutoEdit => (t.mode_auto_edit, t.mode_auto_edit_desc),
        ApprovalModePreset::ReadOnly => (t.mode_read_only, t.mode_read_only_desc),
        ApprovalModePreset::FullAuto => (t.mode_full_auto, t.mode_full_auto_desc),
    }
}

/// Localized human-readable label for [`SubagentStatus`] (never `{status:?}`).
pub fn subagent_status_label(status: SubagentStatus, t: &LocaleTable) -> &'static str {
    match status {
        SubagentStatus::Running => t.conv_subagent_running,
        SubagentStatus::Completed => t.conv_subagent_completed,
        SubagentStatus::Failed => t.conv_subagent_failed,
        SubagentStatus::Cancelled => t.conv_subagent_cancelled,
    }
}

/// Format a relative timestamp cleanly in the active locale.
pub fn format_relative_time(
    ts: DateTime<Utc>,
    now: DateTime<Utc>,
    locale: ResolvedLocale,
) -> String {
    let secs = now.signed_duration_since(ts).num_seconds().max(0);
    match locale {
        ResolvedLocale::ZhCn => {
            if secs < 45 {
                "刚刚".to_owned()
            } else if secs < 3600 {
                format!("{}分钟", secs / 60)
            } else if secs < 86_400 {
                format!("{}小时", secs / 3600)
            } else {
                format!("{}天", secs / 86_400)
            }
        }
        ResolvedLocale::EnUs => {
            if secs < 45 {
                "now".to_owned()
            } else if secs < 3600 {
                format!("{}m", secs / 60)
            } else if secs < 86_400 {
                format!("{}h", secs / 3600)
            } else {
                format!("{}d", secs / 86_400)
            }
        }
    }
}

/// Format a collapsed group of consecutive read-only tool calls (Read + Search).
pub fn format_readonly_tool_group(
    read_count: usize,
    search_count: usize,
    locale: ResolvedLocale,
) -> String {
    match locale {
        ResolvedLocale::ZhCn => match (read_count, search_count) {
            (r, 0) => format!("已读取 {r} 个文件"),
            (0, s) => format!("已执行 {s} 次搜索"),
            (r, s) => format!("已读取 {r} 个文件 · {s} 次搜索"),
        },
        ResolvedLocale::EnUs => match (read_count, search_count) {
            (1, 0) => "Read 1 file".to_owned(),
            (r, 0) => format!("Read {r} files"),
            (0, 1) => "1 search".to_owned(),
            (0, s) => format!("{s} searches"),
            (r, s) => {
                let r_unit = if r == 1 { "file" } else { "files" };
                let s_unit = if s == 1 { "search" } else { "searches" };
                format!("Read {r} {r_unit} · {s} {s_unit}")
            }
        },
    }
}

/// Format pending approval badge text.
pub fn format_pending_badge(count: usize, locale: ResolvedLocale) -> String {
    match locale {
        ResolvedLocale::ZhCn => format!("{count} 项待审批"),
        ResolvedLocale::EnUs => format!("{count} Pending"),
    }
}

/// Format hidden sessions expand label.
pub fn format_show_more_sessions(hidden_count: usize, locale: ResolvedLocale) -> String {
    match locale {
        ResolvedLocale::ZhCn => format!("展开其余 {hidden_count} 个会话"),
        ResolvedLocale::EnUs => format!("Show {hidden_count} more"),
    }
}

/// Format changed file count summary.
pub fn format_files_count(count: usize, locale: ResolvedLocale) -> String {
    match locale {
        ResolvedLocale::ZhCn => format!("{count} 个文件"),
        ResolvedLocale::EnUs => {
            if count == 1 {
                "1 file".to_owned()
            } else {
                format!("{count} files")
            }
        }
    }
}

/// Format inline diff truncation notice.
pub fn format_more_diff_lines(remaining: usize, locale: ResolvedLocale) -> String {
    match locale {
        ResolvedLocale::ZhCn => format!("… 还有 {remaining} 行（点击“查看变更”展开完整内容）"),
        ResolvedLocale::EnUs => {
            format!("… {remaining} more lines (open Diff Inspector for full view)")
        }
    }
}

/// Format character count badge for thinking blocks.
pub fn format_char_count(count: usize, locale: ResolvedLocale) -> String {
    match locale {
        ResolvedLocale::ZhCn => format!("{count} 字"),
        ResolvedLocale::EnUs => format!("{count} chars"),
    }
}

/// Format provider model count badge.
pub fn format_model_count(count: usize, locale: ResolvedLocale) -> String {
    match locale {
        ResolvedLocale::ZhCn => format!("{count} 个模型"),
        ResolvedLocale::EnUs => {
            if count == 1 {
                "1 model".to_owned()
            } else {
                format!("{count} models")
            }
        }
    }
}

/// Format line indicator badge in File Preview.
pub fn format_line_badge(line: u32, locale: ResolvedLocale) -> String {
    match locale {
        ResolvedLocale::ZhCn => format!("第 {line} 行"),
        ResolvedLocale::EnUs => format!("Line {line}"),
    }
}

/// Format localized provider source badge (e.g. `pi-auth`, `pi-models`, `env`, `default`).
pub fn format_provider_source(source: &str, locale: ResolvedLocale) -> String {
    match (source, locale) {
        ("default", ResolvedLocale::ZhCn) => "默认配置".to_owned(),
        ("default", ResolvedLocale::EnUs) => "Default".to_owned(),
        ("env", ResolvedLocale::ZhCn) => "环境变量".to_owned(),
        ("env", ResolvedLocale::EnUs) => "Environment".to_owned(),
        ("pi-auth", ResolvedLocale::ZhCn) => "本地凭证".to_owned(),
        ("pi-auth", ResolvedLocale::EnUs) => "Local Auth".to_owned(),
        ("pi-models", ResolvedLocale::ZhCn) => "模型配置".to_owned(),
        ("pi-models", ResolvedLocale::EnUs) => "Local Models".to_owned(),
        (other, _) => other.to_owned(),
    }
}

/// Localize common discovery notes produced by `amazme-harness::discovery`.
pub fn format_harness_note(note: &str, available: bool, locale: ResolvedLocale) -> String {
    let lower = note.to_ascii_lowercase();
    if lower.contains("jsonl rpc") {
        return match locale {
            ResolvedLocale::ZhCn => "本地 Pi 命令行引擎".to_owned(),
            ResolvedLocale::EnUs => "Local Pi CLI".to_owned(),
        };
    }
    if locale == ResolvedLocale::EnUs {
        return note.to_owned();
    }
    if lower.contains("disabled in settings") || (lower.contains("disabled") && !available) {
        return "已在设置中禁用".to_owned();
    }
    if lower.contains("adapter is not installed") && !available {
        return "已检测到 CLI，但未安装对应的 ACP 适配器".to_owned();
    }
    if lower.contains("not executable") && !available {
        return "配置的路径不存在或不可执行，请检查路径或权限".to_owned();
    }
    if (lower.contains("not found in path")
        || lower.contains("not found on path")
        || lower.contains("not found"))
        && !available
    {
        return "未在系统 PATH 中检测到可执行文件，可在下方配置自定义路径".to_owned();
    }
    if let Some(rest) = note.strip_prefix("DSH workspace at ") {
        return format!("本地 DSH 工作区：{rest}");
    }
    if lower.contains("dsh acp over stdio") {
        return "本地 DeepSeek Harness (ACP)".to_owned();
    }
    if lower.contains("acp stdio adapter detected")
        || lower.contains("configured acp stdio adapter")
    {
        return "已检测到本地 ACP 适配器".to_owned();
    }
    if lower.contains("acp stdio agent detected") || lower.contains("configured custom acp") {
        return "已检测到本地 ACP 代理".to_owned();
    }
    if lower.starts_with("configured ") && available {
        return "已使用自定义驱动引擎配置".to_owned();
    }
    note.to_owned()
}

/// Format discovered harness count toast message.
pub fn format_discovered_harnesses(count: usize, locale: ResolvedLocale) -> String {
    match locale {
        ResolvedLocale::ZhCn => format!("已探测到 {count} 个可用驱动引擎"),
        ResolvedLocale::EnUs => {
            if count == 1 {
                "Discovered 1 available harness".to_owned()
            } else {
                format!("Discovered {count} available harnesses")
            }
        }
    }
}

/// Format provider save toast message.
pub fn format_provider_saved(
    display_name: &str,
    configured: bool,
    locale: ResolvedLocale,
) -> String {
    match (configured, locale) {
        (true, ResolvedLocale::ZhCn) => format!("已保存供应商配置：{display_name}"),
        (false, ResolvedLocale::ZhCn) => format!("已更新供应商配置：{display_name}"),
        (true, ResolvedLocale::EnUs) => format!("Saved provider configuration: {display_name}"),
        (false, ResolvedLocale::EnUs) => format!("Updated provider configuration: {display_name}"),
    }
}

/// Format unavailable harness toast title.
pub fn format_harness_unavailable(display_name: &str, locale: ResolvedLocale) -> String {
    match locale {
        ResolvedLocale::ZhCn => format!("{display_name} 未安装或当前不可用"),
        ResolvedLocale::EnUs => format!("{display_name} is not installed or unavailable"),
    }
}

/// Format failed session start toast title.
pub fn format_session_start_failed(display_name: &str, locale: ResolvedLocale) -> String {
    match locale {
        ResolvedLocale::ZhCn => format!("启动 {display_name} 会话失败"),
        ResolvedLocale::EnUs => format!("Failed to start {display_name} session"),
    }
}

/// Format unavailable harness for resume toast title.
pub fn format_harness_resume_unavailable(display_name: &str, locale: ResolvedLocale) -> String {
    match locale {
        ResolvedLocale::ZhCn => format!("{display_name} 不可用，无法恢复历史会话"),
        ResolvedLocale::EnUs => format!("{display_name} is unavailable to resume session"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn bilingual_tables_are_complete_and_free_of_jargon() {
        for loc in [ResolvedLocale::ZhCn, ResolvedLocale::EnUs] {
            let t = strings(loc);
            assert_eq!(t.locale, loc);
            assert!(!t.settings_title.is_empty());
            assert!(!t.menu.settings.is_empty());
            assert!(!t.conv_welcome_title.is_empty());
            assert!(!t.composer_placeholder_enter.is_empty());
            // Ensure forbidden engineering jargon never leaks into user copy.
            for field in [
                t.conv_card_pi_desc,
                t.conv_card_dsh_desc,
                t.conv_card_acp_desc,
                t.status_local_folder,
                t.inspector_context_title,
                t.composer_placeholder_enter,
            ] {
                assert!(!field.contains("JSONL RPC"), "jargon leaked: {field}");
                assert!(
                    !field.contains("Zero Hidden Context"),
                    "jargon leaked: {field}"
                );
                assert!(!field.contains("no-git"), "jargon leaked: {field}");
                assert!(!field.contains("PTY 88"), "jargon leaked: {field}");
            }
        }
        assert_ne!(ZH_CN.settings_title, EN_US.settings_title);
        assert_ne!(ZH_CN.menu.quit, EN_US.menu.quit);
    }

    #[test]
    fn formatters_produce_localized_output() {
        let now = Utc::now();
        assert_eq!(
            format_relative_time(now - Duration::seconds(10), now, ResolvedLocale::EnUs),
            "now"
        );
        assert_eq!(
            format_relative_time(now - Duration::seconds(10), now, ResolvedLocale::ZhCn),
            "刚刚"
        );
        assert_eq!(
            format_relative_time(now - Duration::minutes(7), now, ResolvedLocale::EnUs),
            "7m"
        );
        assert_eq!(
            format_relative_time(now - Duration::minutes(7), now, ResolvedLocale::ZhCn),
            "7分钟"
        );
        assert_eq!(
            format_readonly_tool_group(4, 2, ResolvedLocale::ZhCn),
            "已读取 4 个文件 · 2 次搜索"
        );
        assert_eq!(
            format_readonly_tool_group(4, 2, ResolvedLocale::EnUs),
            "Read 4 files · 2 searches"
        );
        assert_eq!(
            format_provider_source("pi-auth", ResolvedLocale::ZhCn),
            "本地凭证"
        );
        assert_eq!(
            format_provider_source("pi-models", ResolvedLocale::ZhCn),
            "模型配置"
        );
        assert_eq!(
            format_provider_source("pi-auth", ResolvedLocale::EnUs),
            "Local Auth"
        );
        assert_eq!(
            format_harness_note(
                "Configured command `/no/such/bin` not found or not executable",
                false,
                ResolvedLocale::ZhCn
            ),
            "配置的路径不存在或不可执行，请检查路径或权限"
        );
        assert_eq!(
            format_harness_note(
                "`pi` not found in PATH or ~/.local/bin",
                false,
                ResolvedLocale::ZhCn
            ),
            "未在系统 PATH 中检测到可执行文件，可在下方配置自定义路径"
        );
    }
}
