#!/usr/bin/env node
// Build-time generator (dev only; AmazMe runtime has zero Node dependency).
// Reads a pinned @earendil-works/pi-ai checkout and emits:
//   1. native/providers/builtin_models.json       (Pi models.json format)
//   2. native/providers/generated_catalog.blood   (Blood constants & generated providers/models)
//   3. native/model/generated_allowlist.blood     (Generated HTTPS host allowlist for model worker)

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const NATIVE_DIR = path.resolve(HERE, "..");

const NATIVE_APIS = new Set([
	"openai-completions",
	"openai-responses",
	"anthropic-messages",
	"google-generative-ai",
]);

function parseArgs(argv) {
	let piAiDir = process.env.PI_AI_DIR || "";
	let catalogJson = "";
	for (let i = 0; i < argv.length; i++) {
		const arg = argv[i];
		if (arg === "--pi-ai-dir") {
			piAiDir = argv[++i] || "";
		} else if (arg === "--catalog-json") {
			catalogJson = argv[++i] || "";
		} else if (arg === "-h" || arg === "--help") {
			console.log("Usage: node native/providers/generate_pi_catalog.mjs --pi-ai-dir <path/to/pi/packages/ai> [--catalog-json <models.all.json>]");
			process.exit(0);
		} else {
			throw new Error(`Unknown argument: ${arg}`);
		}
	}
	if (!piAiDir) {
		throw new Error("Missing --pi-ai-dir <path/to/pi/packages/ai> (or PI_AI_DIR env var)");
	}
	return { piAiDir: path.resolve(piAiDir), catalogJson: catalogJson ? path.resolve(catalogJson) : "" };
}

function readText(filePath) {
	return fs.readFileSync(filePath, "utf8");
}

function extractPiVersion(piAiDir) {
	const pkg = JSON.parse(readText(path.join(piAiDir, "package.json")));
	if (!pkg.version) throw new Error("pi-ai package.json missing version");
	return String(pkg.version);
}

function extractProviderIdsFromModelsGenerated(piAiDir) {
	const src = readText(path.join(piAiDir, "src", "models.generated.ts"));
	const ids = [];
	const modelsBlock = src.match(/export const MODELS:[\s\S]*?=\s*\{([\s\S]*?)\};/);
	if (!modelsBlock) throw new Error("Could not parse MODELS export in src/models.generated.ts");
	for (const match of modelsBlock[1].matchAll(/"([a-z0-9-]+)"\s*:/g)) {
		ids.push(match[1]);
	}
	return [...new Set(ids)];
}

function extractEnvHints(piAiDir) {
	const src = readText(path.join(piAiDir, "src", "env-api-keys.ts"));
	const hints = new Map();
	hints.set("github-copilot", "COPILOT_GITHUB_TOKEN");
	hints.set("anthropic", "ANTHROPIC_API_KEY");
	const envMapMatch = src.match(/const envMap:[\s\S]*?=\s*\{([\s\S]*?)\n\t\};/);
	if (envMapMatch) {
		for (const line of envMapMatch[1].split("\n")) {
			const single = line.match(/^\s*(?:"([^"]+)"|([a-zA-Z0-9_-]+))\s*:\s*"([A-Z0-9_]+)"/);
			if (single) {
				hints.set(single[1] || single[2], single[3]);
				continue;
			}
			const multi = line.match(/^\s*(?:"([^"]+)"|([a-zA-Z0-9_-]+))\s*:\s*\[\s*"([A-Z0-9_]+)"/);
			if (multi) {
				hints.set(multi[1] || multi[2], multi[3]);
			}
		}
	}
	return hints;
}

function extractProviderDisplayName(piAiDir, id) {
	const srcPath = path.join(piAiDir, "src", "providers", `${id}.ts`);
	if (!fs.existsSync(srcPath)) return id;
	const src = readText(srcPath);
	const m = src.match(/name:\s*"([^"]+)"/);
	return m ? m[1] : id;
}

function extractHttpsHost(url) {
	if (!url || typeof url !== "string") return null;
	if (!url.startsWith("https://")) return null;
	if (url.includes("{") || url.includes("}") || url.includes("$") || url.includes("@")) return null;
	try {
		const u = new URL(url);
		if (u.protocol !== "https:") return null;
		const host = u.host.toLowerCase();
		if (!host || host === "localhost" || host.startsWith("127.") || host.startsWith("[")) return null;
		return `https://${host}/`;
	} catch {
		return null;
	}
}

function extractCatalogProviderMeta(piAiDir, id) {
	const filePath = path.join(piAiDir, "catalog", "providers", `${id}.ts`);
	if (!fs.existsSync(filePath)) return { apis: [], urls: [], thinkingFormat: "", raw: "" };
	const raw = readText(filePath);
	const apis = [...new Set([...raw.matchAll(/api:\s*["']([^"']+)["']/g)].map((m) => m[1]))];
	// Only pick API endpoint URLs (skip doc comments / docs URLs).
	const codeLines = raw
		.split("\n")
		.filter((line) => !line.trim().startsWith("//") && !line.trim().startsWith("*"))
		.join("\n");
	const urls = [...new Set([...codeLines.matchAll(/https:\/\/[^\s"'`,}]+/g)].map((m) => m[0]))].filter(
		(u) => !u.includes("/docs/") && !u.includes("api-docs.") && !u.includes("github.com") && !u.includes("pricing") && !u.includes("developer-guides"),
	);
	const tfMatch = codeLines.match(/thinkingFormat:\s*["']([^"']+)["']/);
	return { apis, urls, thinkingFormat: tfMatch ? tfMatch[1] : "", raw };
}

// Curated provider overrides (groups, localized primary names, balance endpoints,
// Pi 1.12.0 derived baseUrls/apis/compat for providers whose catalog/providers/*.ts delegates to a helper).
const PI_PROVIDER_DEFAULTS = {
	deepseek: {
		name: "DeepSeek",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://api.deepseek.com",
		compat: {
			thinkingFormat: "deepseek",
			supportsStore: false,
			supportsReasoningEffort: true,
			supportsUsageInStreaming: true,
			maxTokensField: "max_tokens",
			requiresReasoningContentOnAssistantMessages: true,
		},
		balanceUrl: "https://api.deepseek.com/user/balance",
		balanceFormat: "deepseek",
	},
	openai: {
		name: "OpenAI",
		group: "global",
		api: "openai-responses",
		baseUrl: "https://api.openai.com/v1",
		compat: {
			thinkingFormat: "openai",
			supportsDeveloperRole: true,
			supportsReasoningEffort: true,
			supportsUsageInStreaming: true,
		},
	},
	anthropic: {
		name: "Anthropic",
		group: "global",
		api: "anthropic-messages",
		baseUrl: "https://api.anthropic.com",
		compat: { thinkingFormat: "anthropic" },
	},
	google: {
		name: "Google Gemini",
		group: "global",
		api: "google-generative-ai",
		baseUrl: "https://generativelanguage.googleapis.com/v1beta",
		compat: { thinkingFormat: "gemini", googleThinkingConfig: "budget" },
	},
	xai: {
		name: "xAI (Grok)",
		group: "global",
		api: "openai-responses",
		baseUrl: "https://api.x.ai/v1",
		compat: { thinkingFormat: "openai", supportsReasoningEffort: true },
	},
	groq: {
		name: "Groq",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://api.groq.com/openai/v1",
		compat: { thinkingFormat: "openai", supportsReasoningEffort: true, supportsUsageInStreaming: true },
	},
	mistral: {
		name: "Mistral",
		group: "global",
		// Native Mistral OpenAI-compatible chat endpoint works directly in native model worker;
		// Pi's mistral-conversations API is also supported via pi-compat.
		api: "openai-completions",
		baseUrl: "https://api.mistral.ai/v1",
		compat: { thinkingFormat: "openai", supportsReasoningEffort: true, supportsUsageInStreaming: true },
	},
	"zai-coding-cn": {
		name: "智谱 GLM (CN)",
		group: "china",
		api: "openai-completions",
		baseUrl: "https://open.bigmodel.cn/api/coding/paas/v4",
		compat: {
			thinkingFormat: "zai",
			supportsStore: false,
			supportsReasoningEffort: false,
			maxTokensField: "max_tokens",
			zaiToolStream: true,
		},
	},
	zai: {
		name: "Z.AI (Global)",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://api.z.ai/api/coding/paas/v4",
		compat: {
			thinkingFormat: "zai",
			supportsStore: false,
			supportsReasoningEffort: false,
			maxTokensField: "max_tokens",
			zaiToolStream: true,
		},
	},
	"moonshotai-cn": {
		name: "Moonshot / Kimi (CN)",
		group: "china",
		api: "openai-completions",
		baseUrl: "https://api.moonshot.cn/v1",
		compat: {
			thinkingFormat: "deepseek",
			supportsStore: false,
			supportsReasoningEffort: false,
			maxTokensField: "max_tokens",
			requiresReasoningContentOnAssistantMessages: true,
		},
		balanceUrl: "https://api.moonshot.cn/v1/users/me/balance",
		balanceFormat: "generic_cny",
	},
	moonshotai: {
		name: "Moonshot AI (Global)",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://api.moonshot.ai/v1",
		compat: {
			thinkingFormat: "deepseek",
			supportsStore: false,
			supportsReasoningEffort: false,
			maxTokensField: "max_tokens",
			requiresReasoningContentOnAssistantMessages: true,
		},
		balanceUrl: "https://api.moonshot.ai/v1/users/me/balance",
		balanceFormat: "generic_usd",
	},
	"kimi-coding": {
		name: "Kimi For Coding",
		group: "china",
		api: "openai-completions",
		baseUrl: "https://api.kimi.com/coding/v1",
		compat: {
			thinkingFormat: "deepseek",
			supportsStore: false,
			supportsReasoningEffort: false,
			maxTokensField: "max_tokens",
		},
	},
	"minimax-cn": {
		name: "MiniMax (CN)",
		group: "china",
		api: "anthropic-messages",
		baseUrl: "https://api.minimaxi.com/anthropic",
		compat: { thinkingFormat: "anthropic" },
		balanceUrl: "https://api.minimax.chat/v1/user/balance",
		balanceFormat: "generic_cny",
	},
	minimax: {
		name: "MiniMax (Global)",
		group: "global",
		api: "anthropic-messages",
		baseUrl: "https://api.minimax.io/anthropic",
		compat: { thinkingFormat: "anthropic" },
		balanceUrl: "https://api.minimax.chat/v1/user/balance",
		balanceFormat: "generic_usd",
	},
	xiaomi: {
		name: "小米 MiMo",
		group: "china",
		api: "openai-completions",
		baseUrl: "https://api.xiaomimimo.com/v1",
		compat: {
			thinkingFormat: "deepseek",
			supportsStore: false,
			supportsReasoningEffort: false,
			maxTokensField: "max_tokens",
			requiresReasoningContentOnAssistantMessages: true,
		},
	},
	"xiaomi-token-plan-cn": {
		name: "Xiaomi Token Plan CN",
		group: "china",
		api: "openai-completions",
		baseUrl: "https://token-plan-cn.xiaomimimo.com/v1",
		compat: {
			thinkingFormat: "deepseek",
			supportsStore: false,
			supportsReasoningEffort: false,
			requiresReasoningContentOnAssistantMessages: true,
		},
	},
	"xiaomi-token-plan-ams": {
		name: "Xiaomi Token Plan AMS",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://token-plan-ams.xiaomimimo.com/v1",
		compat: {
			thinkingFormat: "deepseek",
			supportsStore: false,
			supportsReasoningEffort: false,
			requiresReasoningContentOnAssistantMessages: true,
		},
	},
	"xiaomi-token-plan-sgp": {
		name: "Xiaomi Token Plan SGP",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://token-plan-sgp.xiaomimimo.com/v1",
		compat: {
			thinkingFormat: "deepseek",
			supportsStore: false,
			supportsReasoningEffort: false,
			requiresReasoningContentOnAssistantMessages: true,
		},
	},
	"qwen-token-plan": {
		name: "Qwen Token Plan Team",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://token-plan.maas.qwencloudapi.com/compatible-mode/v1",
		compat: { thinkingFormat: "qwen", supportsStore: false, supportsReasoningEffort: true },
	},
	"qwen-token-plan-cn": {
		name: "Qwen Token Plan Team CN",
		group: "china",
		api: "openai-completions",
		baseUrl: "https://token-plan.maas.qianwenaiapi.com/compatible-mode/v1",
		compat: { thinkingFormat: "qwen", supportsStore: false, supportsReasoningEffort: true },
	},
	"qwen-token-plan-individual": {
		name: "Qwen Token Plan Individual",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://token-plan.maas.qwencloudapi.com/compatible-mode/v1",
		compat: { thinkingFormat: "qwen", supportsStore: false, supportsReasoningEffort: true },
	},
	"qwen-token-plan-individual-cn": {
		name: "Qwen Token Plan Individual CN",
		group: "china",
		api: "openai-completions",
		baseUrl: "https://token-plan.maas.qianwenaiapi.com/compatible-mode/v1",
		compat: { thinkingFormat: "qwen", supportsStore: false, supportsReasoningEffort: true },
	},
	openrouter: {
		name: "OpenRouter",
		group: "aggregator",
		api: "openai-completions",
		baseUrl: "https://openrouter.ai/api/v1",
		compat: { thinkingFormat: "openrouter", supportsReasoningEffort: true, supportsUsageInStreaming: true },
		balanceUrl: "https://openrouter.ai/api/v1/credits",
		balanceFormat: "openrouter",
	},
	"vercel-ai-gateway": {
		name: "Vercel AI Gateway",
		group: "aggregator",
		api: "openai-completions",
		baseUrl: "https://ai-gateway.vercel.sh/v1",
		compat: { thinkingFormat: "openai", supportsReasoningEffort: true },
	},
	"amazon-bedrock": {
		name: "Amazon Bedrock",
		group: "global",
		api: "bedrock-converse-stream",
		baseUrl: "https://bedrock-runtime.us-east-1.amazonaws.com",
		authKind: "oauth",
	},
	"google-vertex": {
		name: "Google Vertex AI",
		group: "global",
		api: "google-vertex",
		baseUrl: "",
		authKind: "oauth",
	},
	"google-ai-ultra": {
		name: "Google AI Ultra",
		group: "global",
		api: "google-interactions",
		baseUrl: "https://generativelanguage.googleapis.com/v1beta",
		authKind: "oauth",
	},
	"openai-codex": {
		name: "OpenAI Codex",
		group: "global",
		api: "openai-codex-responses",
		baseUrl: "https://chatgpt.com/backend-api",
		authKind: "oauth",
	},
	azure: {
		name: "Azure OpenAI",
		group: "global",
		api: "azure-openai-responses",
		baseUrl: "",
	},
	"github-copilot": {
		name: "GitHub Copilot",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://api.individual.githubcopilot.com",
		authKind: "oauth",
	},
	cerebras: {
		name: "Cerebras",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://api.cerebras.ai/v1",
		compat: { thinkingFormat: "openai", supportsStore: false },
	},
	fireworks: {
		name: "Fireworks",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://api.fireworks.ai/inference/v1",
		compat: { thinkingFormat: "openai" },
	},
	together: {
		name: "Together",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://api.together.ai/v1",
		compat: { thinkingFormat: "together", supportsStore: false, maxTokensField: "max_tokens" },
	},
	nvidia: {
		name: "NVIDIA NIM",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://integrate.api.nvidia.com/v1",
		compat: { thinkingFormat: "openai", supportsStore: false, maxTokensField: "max_tokens" },
	},
	huggingface: {
		name: "Hugging Face",
		group: "aggregator",
		api: "openai-completions",
		baseUrl: "https://router.huggingface.co/v1",
		compat: { thinkingFormat: "openai" },
	},
	baseten: {
		name: "Baseten",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://inference.baseten.co/v1",
		compat: { thinkingFormat: "baseten" },
	},
	"ant-ling": {
		name: "Ant Ling",
		group: "china",
		api: "openai-completions",
		baseUrl: "https://api.ant-ling.com/v1",
		compat: { thinkingFormat: "deepseek", supportsStore: false, supportsReasoningEffort: false, maxTokensField: "max_tokens" },
	},
	meta: {
		name: "Meta",
		group: "global",
		api: "openai-responses",
		baseUrl: "https://api.meta.ai/v1",
		compat: { thinkingFormat: "openai" },
	},
	opencode: {
		name: "OpenCode Zen",
		group: "aggregator",
		api: "openai-completions",
		baseUrl: "https://opencode.ai/zen/v1",
		compat: { thinkingFormat: "openai", supportsStore: false },
	},
	"opencode-go": {
		name: "OpenCode Go",
		group: "aggregator",
		api: "openai-completions",
		baseUrl: "https://opencode.ai/zen/go/v1",
		compat: { thinkingFormat: "openai", supportsStore: false },
	},
	"cloudflare-workers-ai": {
		name: "Cloudflare Workers AI",
		group: "global",
		api: "openai-completions",
		baseUrl: "https://api.cloudflare.com/client/v4/accounts",
		compat: { supportsStore: false },
	},
	"cloudflare-ai-gateway": {
		name: "Cloudflare AI Gateway",
		group: "aggregator",
		api: "openai-completions",
		baseUrl: "https://gateway.ai.cloudflare.com/v1",
		compat: { supportsStore: false, maxTokensField: "max_tokens" },
	},
	typesafe: {
		name: "TypeSafe",
		group: "global",
		api: "typesafe-system-one",
		baseUrl: "https://api.typesafe.ai/v1",
	},
	radius: {
		name: "Radius",
		group: "global",
		api: "pi-messages",
		baseUrl: "",
		authKind: "oauth",
	},
};

// AmazMe built-in China/Local/Custom providers not in Pi 1.12.0's cloud catalog.
const AMAZME_EXTRA_PROVIDERS = [
	{
		id: "qwen-cn",
		name: "通义千问 Qwen / DashScope",
		group: "china",
		api: "openai-completions",
		baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
		authKind: "keychain",
		envHint: "DASHSCOPE_API_KEY",
		compat: {
			thinkingFormat: "qwen",
			supportsStore: false,
			supportsReasoningEffort: false,
			supportsUsageInStreaming: true,
		},
	},
	{
		id: "siliconflow",
		name: "硅基流动 SiliconFlow",
		group: "china",
		api: "openai-completions",
		baseUrl: "https://api.siliconflow.cn/v1",
		authKind: "keychain",
		envHint: "SILICONFLOW_API_KEY",
		compat: {
			thinkingFormat: "qwen",
			supportsStore: false,
			supportsReasoningEffort: false,
			supportsUsageInStreaming: true,
		},
	},
	{
		id: "ollama",
		name: "Ollama (本机)",
		group: "local",
		api: "openai-completions",
		baseUrl: "http://127.0.0.1:11434/v1",
		authKind: "none_local",
		envHint: "",
		compat: { supportsStore: false, supportsUsageInStreaming: true },
	},
	{
		id: "lmstudio",
		name: "LM Studio (本机)",
		group: "local",
		api: "openai-completions",
		baseUrl: "http://127.0.0.1:1234/v1",
		authKind: "none_local",
		envHint: "",
		compat: { supportsStore: false, supportsUsageInStreaming: true },
	},
	{
		id: "custom_openai",
		name: "自定义 OpenAI 兼容",
		group: "custom",
		api: "openai-completions",
		baseUrl: "",
		authKind: "keychain",
		envHint: "",
		compat: { thinkingFormat: "openai", supportsReasoningEffort: true, supportsUsageInStreaming: true },
	},
	{
		id: "custom_anthropic",
		name: "自定义 Anthropic 兼容",
		group: "custom",
		api: "anthropic-messages",
		baseUrl: "",
		authKind: "keychain",
		envHint: "",
		compat: { thinkingFormat: "anthropic" },
	},
];

// Active flagship built-in models aligned with Pi 1.12.0 (USD per 1M tokens).
// Used when offline Pi checkout has gitignored src/providers/data/*.json;
// if hydrated data JSON or --catalog-json is present, it enriches from upstream too.
const CURATED_MODELS = [
	// 1. DeepSeek (directly mirrors Pi 1.12.0 catalog/providers/deepseek.ts)
	{
		provider: "deepseek",
		id: "deepseek-flash",
		name: "DeepSeek V4.1 Flash",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 384000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "high", "max"],
		thinkingLevelMap: { low: "low", high: "high", max: "max", hidden: ["minimal", "medium", "xhigh"] },
		cost: { input: 0.3, output: 1.2, cacheRead: 0.006, cacheWrite: 0 },
		zdrSupported: false,
		isDefault: true,
		compat: {
			thinkingFormat: "deepseek",
			supportsStore: false,
			supportsReasoningEffort: true,
			maxTokensField: "max_tokens",
			requiresReasoningContentOnAssistantMessages: true,
		},
	},
	{
		provider: "deepseek",
		id: "deepseek-v4-pro",
		name: "DeepSeek V4 Pro",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 384000,
		input: ["text"],
		reasoning: true,
		thinkingLevels: ["off", "high", "max"],
		thinkingLevelMap: { high: "high", max: "max", hidden: ["minimal", "low", "medium", "xhigh"] },
		cost: { input: 1.32, output: 3.96, cacheRead: 0.044, cacheWrite: 0 },
		zdrSupported: false,
		compat: {
			thinkingFormat: "deepseek",
			supportsStore: false,
			supportsReasoningEffort: true,
			maxTokensField: "max_tokens",
			requiresReasoningContentOnAssistantMessages: true,
		},
	},
	// 2. OpenAI (active GPT-5.3+ / GPT-6 lineup)
	{
		provider: "openai",
		id: "gpt-6-sol",
		name: "GPT-6 Sol",
		api: "openai-responses",
		contextWindow: 272000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high", "xhigh", "max"],
		cost: { input: 2.0, output: 10.0, cacheRead: 0.2, cacheWrite: 2.5 },
		fastEligible: true,
		zdrSupported: true,
		isDefault: true,
	},
	{
		provider: "openai",
		id: "gpt-6-luna",
		name: "GPT-6 Luna",
		api: "openai-responses",
		contextWindow: 272000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high", "xhigh", "max"],
		cost: { input: 0.1, output: 0.5, cacheRead: 0.01, cacheWrite: 0.125 },
		fastEligible: true,
		zdrSupported: true,
	},
	{
		provider: "openai",
		id: "gpt-6.3-astra",
		name: "GPT-6.3 Astra",
		api: "openai-responses",
		contextWindow: 272000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh", "max"],
		thinkingLevelMap: { hidden: ["off"] },
		cost: { input: 8.0, output: 40.0, cacheRead: 0.4, cacheWrite: 10.0 },
		fastEligible: true,
		zdrSupported: true,
	},
	{
		provider: "openai",
		id: "gpt-5.5",
		name: "GPT-5.5",
		api: "openai-responses",
		contextWindow: 272000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high", "xhigh"],
		cost: { input: 5.0, output: 30.0, cacheRead: 0.5, cacheWrite: 0 },
		fastEligible: true,
		zdrSupported: true,
	},
	{
		provider: "openai",
		id: "gpt-5.4",
		name: "GPT-5.4",
		api: "openai-responses",
		contextWindow: 272000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high", "xhigh"],
		cost: { input: 2.5, output: 15.0, cacheRead: 0.25, cacheWrite: 0 },
		fastEligible: true,
		zdrSupported: true,
	},
	{
		provider: "openai",
		id: "gpt-5.4-mini",
		name: "GPT-5.4 Mini",
		api: "openai-responses",
		contextWindow: 400000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high", "xhigh"],
		cost: { input: 0.75, output: 4.5, cacheRead: 0.075, cacheWrite: 0 },
		fastEligible: true,
		zdrSupported: true,
	},
	{
		provider: "openai",
		id: "gpt-5.3-codex",
		name: "GPT-5.3 Codex",
		api: "openai-responses",
		contextWindow: 400000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high", "xhigh"],
		cost: { input: 1.75, output: 14.0, cacheRead: 0.175, cacheWrite: 0 },
		fastEligible: true,
		zdrSupported: true,
	},
	// 3. Anthropic (Claude 4.6 / 5.5 / 5.6 lineup)
	{
		provider: "anthropic",
		id: "claude-sonnet-5-6",
		name: "Claude Sonnet 5.6",
		api: "anthropic-messages",
		contextWindow: 1000000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh", "max"],
		cost: { input: 2.0, output: 10.0, cacheRead: 0.1, cacheWrite: 2.5 },
		zdrSupported: true,
		isDefault: true,
	},
	{
		provider: "anthropic",
		id: "claude-opus-5-6",
		name: "Claude Opus 5.6",
		api: "anthropic-messages",
		contextWindow: 1000000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh", "max"],
		cost: { input: 4.0, output: 20.0, cacheRead: 0.2, cacheWrite: 5.0 },
		zdrSupported: true,
	},
	{
		provider: "anthropic",
		id: "claude-haiku-5-5",
		name: "Claude Haiku 5.5",
		api: "anthropic-messages",
		contextWindow: 1000000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh", "max"],
		cost: { input: 0.1, output: 0.5, cacheRead: 0.01, cacheWrite: 0.125 },
		zdrSupported: true,
	},
	{
		provider: "anthropic",
		id: "claude-sonnet-4-6",
		name: "Claude Sonnet 4.6",
		api: "anthropic-messages",
		contextWindow: 1000000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high", "max"],
		cost: { input: 3.0, output: 15.0, cacheRead: 0.3, cacheWrite: 3.75 },
		zdrSupported: true,
	},
	{
		provider: "anthropic",
		id: "claude-opus-4-6",
		name: "Claude Opus 4.6",
		api: "anthropic-messages",
		contextWindow: 1000000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high", "max"],
		cost: { input: 5.0, output: 25.0, cacheRead: 0.5, cacheWrite: 6.25 },
		zdrSupported: true,
	},
	// 4. Google (canonical Pi provider ID "google"; legacy alias "gemini")
	{
		provider: "google",
		id: "gemini-3.5-flash",
		name: "Gemini 3.5 Flash",
		api: "google-generative-ai",
		contextWindow: 1048576,
		maxTokens: 65536,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["minimal", "low", "medium", "high"],
		cost: { input: 1.5, output: 7.5, cacheRead: 0.15, cacheWrite: 0 },
		zdrSupported: true,
		isDefault: true,
	},
	{
		provider: "google",
		id: "gemini-3.5-flash-lite",
		name: "Gemini 3.5 Flash Lite",
		api: "google-generative-ai",
		contextWindow: 1048576,
		maxTokens: 65536,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["minimal", "low", "medium", "high"],
		cost: { input: 0.3, output: 2.5, cacheRead: 0.03, cacheWrite: 0 },
		zdrSupported: true,
	},
	{
		provider: "google",
		id: "gemini-4-neon",
		name: "Gemini 4 Neon",
		api: "google-generative-ai",
		contextWindow: 1048576,
		maxTokens: 65536,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh"],
		cost: { input: 3.0, output: 15.0, cacheRead: 0.15, cacheWrite: 0 },
		zdrSupported: true,
	},
	{
		provider: "google",
		id: "gemini-4-hydrogen",
		name: "Gemini 4 Hydrogen",
		api: "google-generative-ai",
		contextWindow: 1048576,
		maxTokens: 65536,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh"],
		cost: { input: 1.5, output: 7.5, cacheRead: 0.075, cacheWrite: 0 },
		zdrSupported: true,
	},
	// 5. xAI
	{
		provider: "xai",
		id: "grok-4.7",
		name: "Grok 4.7",
		api: "openai-responses",
		contextWindow: 500000,
		maxTokens: 500000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh"],
		thinkingLevelMap: { hidden: ["off", "minimal"] },
		cost: { input: 2.0, output: 6.0, cacheRead: 0.5, cacheWrite: 0 },
		isDefault: true,
	},
	{
		provider: "xai",
		id: "grok-4.6",
		name: "Grok 4.6",
		api: "openai-responses",
		contextWindow: 500000,
		maxTokens: 500000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh"],
		thinkingLevelMap: { hidden: ["off", "minimal"] },
		cost: { input: 2.0, output: 6.0, cacheRead: 0.5, cacheWrite: 0 },
	},
	{
		provider: "xai",
		id: "grok-4.3",
		name: "Grok 4.3",
		api: "openai-responses",
		contextWindow: 1000000,
		maxTokens: 30000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high", "xhigh"],
		cost: { input: 1.25, output: 2.5, cacheRead: 0.2, cacheWrite: 0 },
	},
	// 6. Zhipu GLM (zai-coding-cn + zai)
	{
		provider: "zai-coding-cn",
		id: "glm-5.4",
		name: "GLM-5.4",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 131072,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "high", "max"],
		cost: { input: 1.4, output: 4.4, cacheRead: 0.26, cacheWrite: 0 },
		isDefault: true,
		compat: { thinkingFormat: "zai", supportsStore: false, supportsReasoningEffort: false, maxTokensField: "max_tokens", zaiToolStream: true },
	},
	{
		provider: "zai-coding-cn",
		id: "glm-5.3-flash",
		name: "GLM-5.3 Flash",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 131072,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "high", "max"],
		cost: { input: 0.15, output: 0.5, cacheRead: 0.03, cacheWrite: 0 },
		compat: { thinkingFormat: "zai", supportsStore: false, supportsReasoningEffort: false, maxTokensField: "max_tokens", zaiToolStream: true },
	},
	{
		provider: "zai-coding-cn",
		id: "glm-5.3",
		name: "GLM-5.3",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 131072,
		input: ["text"],
		reasoning: true,
		thinkingLevels: ["low", "high", "max"],
		cost: { input: 1.4, output: 4.4, cacheRead: 0.26, cacheWrite: 0 },
		compat: { thinkingFormat: "zai", supportsStore: false, supportsReasoningEffort: false, maxTokensField: "max_tokens", zaiToolStream: true },
	},
	{
		provider: "zai",
		id: "glm-5.4",
		name: "GLM-5.4",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 131072,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "high", "max"],
		cost: { input: 1.4, output: 4.4, cacheRead: 0.26, cacheWrite: 0 },
		isDefault: true,
		compat: { thinkingFormat: "zai", supportsStore: false, supportsReasoningEffort: false, maxTokensField: "max_tokens", zaiToolStream: true },
	},
	// 7. Moonshot / Kimi (canonical Pi IDs "moonshotai-cn", "moonshotai", "kimi-coding")
	{
		provider: "moonshotai-cn",
		id: "kimi-k3.1-pro",
		name: "Kimi K3.1 Pro",
		api: "openai-completions",
		contextWindow: 1048576,
		maxTokens: 1048576,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "high", "max"],
		cost: { input: 2.0, output: 10.0, cacheRead: 0.2, cacheWrite: 0 },
		isDefault: true,
		compat: { thinkingFormat: "openai", supportsStore: false, supportsReasoningEffort: true, maxTokensField: "max_tokens", requiresReasoningContentOnAssistantMessages: true },
	},
	{
		provider: "moonshotai-cn",
		id: "kimi-k3",
		name: "Kimi K3",
		api: "openai-completions",
		contextWindow: 1048576,
		maxTokens: 1048576,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "high", "max"],
		cost: { input: 3.0, output: 15.0, cacheRead: 0.3, cacheWrite: 0 },
		compat: { thinkingFormat: "openai", supportsStore: false, supportsReasoningEffort: true, maxTokensField: "max_tokens", requiresReasoningContentOnAssistantMessages: true },
	},
	{
		provider: "moonshotai-cn",
		id: "kimi-k2.7-code",
		name: "Kimi K2.7 Code",
		api: "openai-completions",
		contextWindow: 262144,
		maxTokens: 262144,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "high"],
		thinkingLevelMap: { hidden: ["off"] },
		cost: { input: 0.95, output: 4.0, cacheRead: 0.19, cacheWrite: 0 },
		compat: { thinkingFormat: "deepseek", supportsStore: false, supportsReasoningEffort: false, maxTokensField: "max_tokens" },
	},
	{
		provider: "moonshotai",
		id: "kimi-k3.1-pro",
		name: "Kimi K3.1 Pro",
		api: "openai-completions",
		contextWindow: 1048576,
		maxTokens: 1048576,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "high", "max"],
		cost: { input: 2.0, output: 10.0, cacheRead: 0.2, cacheWrite: 0 },
		isDefault: true,
		compat: { thinkingFormat: "openai", supportsStore: false, supportsReasoningEffort: true, maxTokensField: "max_tokens", requiresReasoningContentOnAssistantMessages: true },
	},
	{
		provider: "kimi-coding",
		id: "k3.1-pro",
		name: "Kimi K3.1 Pro (Coding)",
		api: "openai-completions",
		contextWindow: 1048576,
		maxTokens: 1048576,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "high", "max"],
		thinkingLevelMap: { hidden: ["off"] },
		cost: { input: 2.0, output: 10.0, cacheRead: 0.2, cacheWrite: 0 },
		isDefault: true,
		compat: { thinkingFormat: "openai", supportsStore: false, supportsReasoningEffort: true, maxTokensField: "max_tokens", requiresReasoningContentOnAssistantMessages: true },
	},
	{
		provider: "kimi-coding",
		id: "k3",
		name: "Kimi K3 (Coding)",
		api: "openai-completions",
		contextWindow: 1048576,
		maxTokens: 1048576,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "high", "max"],
		thinkingLevelMap: { hidden: ["off"] },
		cost: { input: 3.0, output: 15.0, cacheRead: 0.3, cacheWrite: 0 },
		compat: { thinkingFormat: "openai", supportsStore: false, supportsReasoningEffort: true, maxTokensField: "max_tokens", requiresReasoningContentOnAssistantMessages: true },
	},
	{
		provider: "kimi-coding",
		id: "kimi-for-coding",
		name: "Kimi For Coding",
		api: "openai-completions",
		contextWindow: 262144,
		maxTokens: 262144,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "high"],
		thinkingLevelMap: { hidden: ["off"] },
		cost: { input: 0.95, output: 4.0, cacheRead: 0.19, cacheWrite: 0 },
		compat: { thinkingFormat: "deepseek", supportsStore: false, supportsReasoningEffort: false, maxTokensField: "max_tokens" },
	},
	// 8. MiniMax (minimax-cn + minimax)
	{
		provider: "minimax-cn",
		id: "MiniMax-M4",
		name: "MiniMax M4",
		api: "anthropic-messages",
		contextWindow: 1000000,
		maxTokens: 262144,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh", "max"],
		cost: { input: 0.8, output: 3.1, cacheRead: 0.05, cacheWrite: 0 },
		isDefault: true,
	},
	{
		provider: "minimax-cn",
		id: "MiniMax-M3.1-Flash",
		name: "MiniMax M3.1 Flash",
		api: "anthropic-messages",
		contextWindow: 1000000,
		maxTokens: 524288,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh", "max"],
		cost: { input: 0.15, output: 0.6, cacheRead: 0.015, cacheWrite: 0 },
	},
	{
		provider: "minimax-cn",
		id: "MiniMax-M3",
		name: "MiniMax M3",
		api: "anthropic-messages",
		contextWindow: 1000000,
		maxTokens: 524288,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "high"],
		cost: { input: 0.3, output: 1.2, cacheRead: 0.06, cacheWrite: 0 },
	},
	{
		provider: "minimax",
		id: "MiniMax-M4",
		name: "MiniMax M4",
		api: "anthropic-messages",
		contextWindow: 1000000,
		maxTokens: 262144,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh", "max"],
		cost: { input: 0.8, output: 3.1, cacheRead: 0.05, cacheWrite: 0 },
		isDefault: true,
	},
	// 9. Qwen / DashScope (qwen-cn) & Qwen Token Plan (CN)
	{
		provider: "qwen-cn",
		id: "qwen4-max",
		name: "Qwen4 Max",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 262144,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "high", "xhigh"],
		cost: { input: 2.0, output: 6.0, cacheRead: 0.25, cacheWrite: 0 },
		isDefault: true,
		compat: { thinkingFormat: "qwen", supportsStore: false, supportsReasoningEffort: false },
	},
	{
		provider: "qwen-cn",
		id: "qwen3.8-max",
		name: "Qwen3.8 Max",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 131072,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "xhigh"],
		cost: { input: 2.0, output: 6.0, cacheRead: 0.25, cacheWrite: 2.5 },
		compat: { thinkingFormat: "qwen", supportsStore: false, supportsReasoningEffort: false },
	},
	{
		provider: "qwen-cn",
		id: "qwen3.8-flash",
		name: "Qwen3.8 Flash",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 131072,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "xhigh"],
		cost: { input: 0.16, output: 0.47, cacheRead: 0.016, cacheWrite: 0 },
		compat: { thinkingFormat: "qwen", supportsStore: false, supportsReasoningEffort: false },
	},
	// 10. SiliconFlow
	{
		provider: "siliconflow",
		id: "deepseek-ai/DeepSeek-V4.1-Flash",
		name: "DeepSeek V4.1 Flash (SF)",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 131072,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "high"],
		cost: { input: 0.15, output: 0.6, cacheRead: 0.01, cacheWrite: 0 },
		isDefault: true,
		compat: { thinkingFormat: "qwen", supportsStore: false, supportsReasoningEffort: false },
	},
	{
		provider: "siliconflow",
		id: "Qwen/Qwen3.8-Max",
		name: "Qwen3.8 Max (SF)",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 131072,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "high"],
		cost: { input: 1.5, output: 4.5, cacheRead: 0.2, cacheWrite: 0 },
		compat: { thinkingFormat: "qwen", supportsStore: false, supportsReasoningEffort: false },
	},
	{
		provider: "siliconflow",
		id: "Pro/zai-org/GLM-5.3",
		name: "GLM-5.3 (SF)",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 131072,
		input: ["text"],
		reasoning: true,
		thinkingLevels: ["off", "high"],
		cost: { input: 1.0, output: 3.2, cacheRead: 0.2, cacheWrite: 0 },
		compat: { thinkingFormat: "qwen", supportsStore: false, supportsReasoningEffort: false },
	},
	// 11. Xiaomi MiMo
	{
		provider: "xiaomi",
		id: "mimo-v2.6-pro",
		name: "MiMo V2.6 Pro",
		api: "openai-completions",
		contextWindow: 1048576,
		maxTokens: 131072,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "high"],
		thinkingLevelMap: { off: "off", high: "high", hidden: ["minimal", "low", "medium", "xhigh", "max"] },
		cost: { input: 0.435, output: 0.87, cacheRead: 0.0036, cacheWrite: 0 },
		isDefault: true,
		compat: { thinkingFormat: "deepseek", supportsStore: false, supportsReasoningEffort: false, requiresReasoningContentOnAssistantMessages: true },
	},
	{
		provider: "xiaomi",
		id: "mimo-v2.6-flash",
		name: "MiMo V2.6 Flash",
		api: "openai-completions",
		contextWindow: 1048576,
		maxTokens: 131072,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "high"],
		thinkingLevelMap: { off: "off", high: "high", hidden: ["minimal", "low", "medium", "xhigh", "max"] },
		cost: { input: 0.14, output: 0.28, cacheRead: 0.0028, cacheWrite: 0 },
		compat: { thinkingFormat: "deepseek", supportsStore: false, supportsReasoningEffort: false, requiresReasoningContentOnAssistantMessages: true },
	},
	// 12. Groq
	{
		provider: "groq",
		id: "openai/gpt-oss-120b",
		name: "GPT OSS 120B (Groq)",
		api: "openai-completions",
		contextWindow: 131072,
		maxTokens: 65536,
		input: ["text"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high"],
		cost: { input: 0.33, output: 0.71, cacheRead: 0.17, cacheWrite: 0 },
		isDefault: true,
		compat: { thinkingFormat: "openai", supportsReasoningEffort: true },
	},
	{
		provider: "groq",
		id: "qwen/qwen3.8-27b",
		name: "Qwen3.8 27B (Groq)",
		api: "openai-completions",
		contextWindow: 131072,
		maxTokens: 16384,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high"],
		cost: { input: 0.8, output: 4.0, cacheRead: 0, cacheWrite: 0 },
		compat: { thinkingFormat: "openai", supportsReasoningEffort: true },
	},
	// 13. Mistral
	{
		provider: "mistral",
		id: "mistral-large-latest",
		name: "Mistral Large 4",
		api: "openai-completions",
		contextWindow: 1048576,
		maxTokens: 262144,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high"],
		cost: { input: 0.7, output: 2.1, cacheRead: 0.07, cacheWrite: 0 },
		isDefault: true,
		compat: { thinkingFormat: "openai", supportsReasoningEffort: true },
	},
	{
		provider: "mistral",
		id: "mistral-5-flash",
		name: "Mistral 5 Flash",
		api: "openai-completions",
		contextWindow: 1048576,
		maxTokens: 256000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "high", "max"],
		cost: { input: 0.21, output: 0.6, cacheRead: 0.025, cacheWrite: 0 },
		compat: { thinkingFormat: "openai", supportsReasoningEffort: true },
	},
	// 14. OpenRouter
	{
		provider: "openrouter",
		id: "auto",
		name: "OpenRouter Auto",
		api: "openai-completions",
		contextWindow: 2000000,
		maxTokens: 30000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high"],
		cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
		isDefault: true,
		compat: { thinkingFormat: "openrouter", supportsReasoningEffort: true },
	},
	{
		provider: "openrouter",
		id: "anthropic/claude-sonnet-5.6",
		name: "Claude Sonnet 5.6 (OR)",
		api: "openai-completions",
		contextWindow: 1000000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["low", "medium", "high", "xhigh", "max"],
		cost: { input: 2.0, output: 10.0, cacheRead: 0.1, cacheWrite: 2.5 },
		compat: { thinkingFormat: "openrouter", supportsReasoningEffort: true },
	},
	{
		provider: "openrouter",
		id: "openai/gpt-6-sol",
		name: "GPT-6 Sol (OR)",
		api: "openai-completions",
		contextWindow: 1050000,
		maxTokens: 128000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "medium", "high", "xhigh", "max"],
		cost: { input: 2.0, output: 10.0, cacheRead: 0.2, cacheWrite: 2.5 },
		compat: { thinkingFormat: "openrouter", supportsReasoningEffort: true },
	},
	{
		provider: "openrouter",
		id: "deepseek/deepseek-v4.1-flash",
		name: "DeepSeek V4.1 Flash (OR)",
		api: "openai-completions",
		contextWindow: 1048576,
		maxTokens: 384000,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["off", "low", "high", "max"],
		cost: { input: 0.05, output: 0.24, cacheRead: 0.018, cacheWrite: 0 },
		compat: { thinkingFormat: "openrouter", supportsReasoningEffort: true, requiresReasoningContentOnAssistantMessages: true },
	},
	{
		provider: "openrouter",
		id: "google/gemini-3.5-flash",
		name: "Gemini 3.5 Flash (OR)",
		api: "openai-completions",
		contextWindow: 1048576,
		maxTokens: 65536,
		input: ["text", "image"],
		reasoning: true,
		thinkingLevels: ["minimal", "low", "medium", "high"],
		cost: { input: 1.5, output: 9.0, cacheRead: 0.15, cacheWrite: 0.083 },
		compat: { thinkingFormat: "openrouter", supportsReasoningEffort: true },
	},
	// 15. Local (Ollama & LM Studio)
	{
		provider: "ollama",
		id: "qwen2.5-coder:32b",
		name: "Ollama · Qwen2.5 Coder 32B",
		api: "openai-completions",
		contextWindow: 65536,
		maxTokens: 8192,
		input: ["text"],
		reasoning: false,
		thinkingLevels: ["off"],
		cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
		zdrSupported: true,
		isDefault: true,
	},
	{
		provider: "ollama",
		id: "deepseek-r1:32b",
		name: "Ollama · DeepSeek R1 32B",
		api: "openai-completions",
		contextWindow: 128000,
		maxTokens: 16384,
		input: ["text"],
		reasoning: true,
		thinkingLevels: ["off", "high"],
		cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
		zdrSupported: true,
	},
	{
		provider: "lmstudio",
		id: "local-model",
		name: "LM Studio · Loaded Model",
		api: "openai-completions",
		contextWindow: 65536,
		maxTokens: 8192,
		input: ["text"],
		reasoning: false,
		thinkingLevels: ["off"],
		cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
		zdrSupported: true,
		isDefault: true,
	},
];

// Ordering: primary AmazMe 19 providers first (so UI lists stay familiar), followed by remaining Pi 1.12.0 providers.
const PRIMARY_PROVIDER_ORDER = [
	"deepseek",
	"openai",
	"anthropic",
	"google",
	"xai",
	"groq",
	"mistral",
	"zai-coding-cn",
	"moonshotai-cn",
	"kimi-coding",
	"minimax-cn",
	"qwen-cn",
	"siliconflow",
	"xiaomi",
	"openrouter",
	"ollama",
	"lmstudio",
	"custom_openai",
	"custom_anthropic",
];

function legacyProtocolFor(id, api) {
	if (id === "ollama" || id === "lmstudio") return "local";
	if (id === "custom_openai") return "custom";
	switch (api) {
		case "openai-responses":
			return "openai_responses";
		case "anthropic-messages":
			return "anthropic";
		case "google-generative-ai":
			return "gemini";
		case "openai-completions":
			return id === "deepseek" ? "deepseek" : "openai_compat";
		default:
			return api;
	}
}

function usdToMicros(usd) {
	return Math.round((Number(usd) || 0) * 1_000_000);
}

function bloodStr(s) {
	return JSON.stringify(String(s ?? ""));
}

function bloodOptBool(v) {
	if (v === true) return ".Some(true)";
	if (v === false) return ".Some(false)";
	return ".None";
}

function formatCompatBlood(compat) {
	if (!compat || Object.keys(compat).length === 0) return "ModelCompat {}";
	const parts = [];
	if (compat.thinkingFormat) parts.push(`thinking_format: ${bloodStr(compat.thinkingFormat)}`);
	if (compat.supportsStore !== undefined) parts.push(`supports_store: ${bloodOptBool(compat.supportsStore)}`);
	if (compat.supportsDeveloperRole !== undefined) parts.push(`supports_developer_role: ${bloodOptBool(compat.supportsDeveloperRole)}`);
	if (compat.supportsReasoningEffort !== undefined) parts.push(`supports_reasoning_effort: ${bloodOptBool(compat.supportsReasoningEffort)}`);
	if (compat.supportsUsageInStreaming !== undefined) parts.push(`supports_usage_in_streaming: ${bloodOptBool(compat.supportsUsageInStreaming)}`);
	if (compat.maxTokensField) parts.push(`max_tokens_field: ${bloodStr(compat.maxTokensField)}`);
	if (compat.requiresReasoningContentOnAssistantMessages !== undefined) {
		parts.push(`requires_reasoning_content_on_assistant_messages: ${bloodOptBool(compat.requiresReasoningContentOnAssistantMessages)}`);
	}
	if (compat.requiresToolResultName !== undefined) parts.push(`requires_tool_result_name: ${bloodOptBool(compat.requiresToolResultName)}`);
	if (compat.requiresNonNullAssistantContent !== undefined) parts.push(`requires_non_null_assistant_content: ${bloodOptBool(compat.requiresNonNullAssistantContent)}`);
	if (compat.zaiToolStream !== undefined) parts.push(`zai_tool_stream: ${bloodOptBool(compat.zaiToolStream)}`);
	if (compat.thinkingTokenBudgetField) parts.push(`thinking_token_budget_field: ${bloodStr(compat.thinkingTokenBudgetField)}`);
	if (compat.forceAdaptiveThinking !== undefined) parts.push(`force_adaptive_thinking: ${bloodOptBool(compat.forceAdaptiveThinking)}`);
	if (compat.googleThinkingConfig) parts.push(`google_thinking_config: ${bloodStr(compat.googleThinkingConfig)}`);
	return parts.length === 0 ? "ModelCompat {}" : `ModelCompat { ${parts.join(", ")} }`;
}

function formatThinkingMapBlood(map) {
	if (!map || Object.keys(map).length === 0) return "ThinkingLevelMap {}";
	const parts = [];
	for (const k of ["off", "minimal", "low", "medium", "high", "xhigh", "max"]) {
		if (typeof map[k] === "string" && map[k].length > 0) {
			parts.push(`${k}: ${bloodStr(map[k])}`);
		}
	}
	if (Array.isArray(map.hidden) && map.hidden.length > 0) {
		parts.push(`hidden: [${map.hidden.map(bloodStr).join(", ")}]`);
	}
	return parts.length === 0 ? "ThinkingLevelMap {}" : `ThinkingLevelMap { ${parts.join(", ")} }`;
}

function toPiModelsJsonCompat(compat) {
	if (!compat) return undefined;
	const out = {};
	for (const [k, v] of Object.entries(compat)) {
		if (v !== undefined && v !== "") out[k] = v;
	}
	return Object.keys(out).length > 0 ? out : undefined;
}

function toPiThinkingLevelMap(map) {
	if (!map) return undefined;
	const out = {};
	for (const k of ["off", "minimal", "low", "medium", "high", "xhigh", "max"]) {
		if (typeof map[k] === "string" && map[k].length > 0) out[k] = map[k];
	}
	if (Array.isArray(map.hidden)) {
		for (const h of map.hidden) out[h] = null;
	}
	return Object.keys(out).length > 0 ? out : undefined;
}

function main() {
	const { piAiDir, catalogJson } = parseArgs(process.argv.slice(2));
	const piVersion = extractPiVersion(piAiDir);
	const piProviderIds = extractProviderIdsFromModelsGenerated(piAiDir);
	const envHints = extractEnvHints(piAiDir);

	// Optional hydrated Pi catalog data if available locally.
	let hydratedCatalog = null;
	if (catalogJson && fs.existsSync(catalogJson)) {
		hydratedCatalog = JSON.parse(readText(catalogJson));
	}

	const providersById = new Map();

	for (const id of piProviderIds) {
		const meta = extractCatalogProviderMeta(piAiDir, id);
		const defaults = PI_PROVIDER_DEFAULTS[id] || {};
		const api = defaults.api || meta.apis[0] || "openai-completions";
		const baseUrl = defaults.baseUrl !== undefined ? defaults.baseUrl : (meta.urls[0] || "");
		const compat = defaults.compat || (meta.thinkingFormat ? { thinkingFormat: meta.thinkingFormat } : {});
		const displayName = defaults.name || extractProviderDisplayName(piAiDir, id);
		providersById.set(id, {
			id,
			name: displayName,
			group: defaults.group || "global",
			api,
			protocol: legacyProtocolFor(id, api),
			baseUrl,
			authKind: defaults.authKind || "keychain",
			envHint: defaults.envHint !== undefined ? defaults.envHint : (envHints.get(id) || ""),
			thinkingFormat: compat.thinkingFormat || meta.thinkingFormat || "",
			compat,
			balanceUrl: defaults.balanceUrl || "",
			balanceFormat: defaults.balanceFormat || "",
			nativeDispatch: NATIVE_APIS.has(api),
			extraUrls: meta.urls,
		});
	}

	for (const extra of AMAZME_EXTRA_PROVIDERS) {
		providersById.set(extra.id, {
			...extra,
			protocol: legacyProtocolFor(extra.id, extra.api),
			thinkingFormat: extra.compat?.thinkingFormat || "",
			balanceUrl: extra.balanceUrl || "",
			balanceFormat: extra.balanceFormat || "",
			nativeDispatch: NATIVE_APIS.has(extra.api),
			extraUrls: [],
		});
	}

	// Deterministic provider order: primary 19 first, then remaining Pi providers sorted alphabetically.
	const orderedProviders = [];
	const seenOrder = new Set();
	for (const id of PRIMARY_PROVIDER_ORDER) {
		if (providersById.has(id)) {
			orderedProviders.push(providersById.get(id));
			seenOrder.add(id);
		}
	}
	for (const id of [...providersById.keys()].sort()) {
		if (!seenOrder.has(id)) {
			orderedProviders.push(providersById.get(id));
			seenOrder.add(id);
		}
	}

	// Merge curated models with any hydrated models if provided (keeping curated flagship models first).
	const models = [...CURATED_MODELS];
	const modelKeys = new Set(models.map((m) => `${m.provider}:${m.id}`));
	if (hydratedCatalog && typeof hydratedCatalog === "object") {
		for (const [provId, entries] of Object.entries(hydratedCatalog)) {
			if (!Array.isArray(entries) || !providersById.has(provId)) continue;
			for (const entry of entries) {
				if (entry.type !== "chat" || !entry.id) continue;
				const key = `${provId}:${entry.id}`;
				if (modelKeys.has(key)) continue;
				modelKeys.add(key);
				models.push({
					provider: provId,
					id: entry.id,
					name: entry.name || entry.id,
					api: entry.api || providersById.get(provId).api,
					baseUrl: entry.baseUrl || "",
					contextWindow: entry.contextWindow || 128000,
					maxTokens: entry.maxTokens || 16384,
					input: Array.isArray(entry.input) ? entry.input : ["text"],
					reasoning: Boolean(entry.reasoning),
					thinkingLevels: entry.reasoning ? ["off", "low", "medium", "high"] : ["off"],
					thinkingLevelMap: entry.thinkingLevelMap || undefined,
					cost: entry.cost || { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
					compat: entry.compat || undefined,
				});
			}
		}
	}

	// Collect all allowed built-in HTTPS hosts from providers, models, Pi catalog URLs, and official balance endpoints.
	const httpsHosts = new Set();
	for (const p of orderedProviders) {
		for (const candidate of [p.baseUrl, p.balanceUrl, ...(p.extraUrls || [])]) {
			const h = extractHttpsHost(candidate);
			if (h) httpsHosts.add(h);
		}
	}
	for (const m of models) {
		const h = extractHttpsHost(m.baseUrl);
		if (h) httpsHosts.add(h);
	}
	// Official additional regional / balance hosts from Pi & AmazMe built-ins.
	for (const extraUrl of [
		"https://dashscope-intl.aliyuncs.com/",
		"https://api.commandcode.ai/",
		"https://bedrock-runtime.eu-central-1.amazonaws.com/",
	]) {
		const h = extractHttpsHost(extraUrl);
		if (h) httpsHosts.add(h);
	}
	const sortedHosts = [...httpsHosts].sort();

	// 1. Emit native/providers/builtin_models.json (Pi models.json format)
	const modelsByProvider = new Map();
	for (const m of models) {
		if (!modelsByProvider.has(m.provider)) modelsByProvider.set(m.provider, []);
		modelsByProvider.get(m.provider).push(m);
	}
	const piModelsJson = {
		$schema: "https://pi.dev/schemas/models.json",
		providers: {},
	};
	for (const p of orderedProviders) {
		const pModels = modelsByProvider.get(p.id) || [];
		const entry = {
			name: p.name,
			api: p.api,
		};
		if (p.baseUrl) entry.baseUrl = p.baseUrl;
		const piCompat = toPiModelsJsonCompat(p.compat);
		if (piCompat) entry.compat = piCompat;
		if (pModels.length > 0) {
			entry.models = pModels.map((m) => {
				const out = {
					id: m.id,
					name: m.name,
					api: m.api || p.api,
					reasoning: Boolean(m.reasoning),
					input: m.input || ["text"],
					cost: {
						input: m.cost?.input || 0,
						output: m.cost?.output || 0,
						cacheRead: m.cost?.cacheRead || 0,
						cacheWrite: m.cost?.cacheWrite || 0,
					},
					contextWindow: m.contextWindow,
					maxTokens: m.maxTokens,
				};
				if (m.baseUrl) out.baseUrl = m.baseUrl;
				const mc = toPiModelsJsonCompat(m.compat);
				if (mc) out.compat = mc;
				const tm = toPiThinkingLevelMap(m.thinkingLevelMap);
				if (tm) out.thinkingLevelMap = tm;
				return out;
			});
		}
		piModelsJson.providers[p.id] = entry;
	}
	fs.writeFileSync(
		path.join(HERE, "builtin_models.json"),
		`${JSON.stringify(piModelsJson, null, 2)}\n`,
		"utf8",
	);

	// 2. Emit native/providers/generated_catalog.blood
	const catLines = [];
	catLines.push("// Auto-generated by native/providers/generate_pi_catalog.mjs");
	catLines.push(`// Source: @earendil-works/pi-ai ${piVersion} (pinned build-time snapshot; zero runtime Node dependency)`);
	catLines.push("// Do not edit manually.");
	catLines.push("");
	catLines.push("namespace providers");
	catLines.push("");
	catLines.push(`pub const GENERATED_PI_VERSION: str = ${bloodStr(piVersion)}`);
	catLines.push("");
	catLines.push("pub fn generated_providers() -> Vec<ProviderPreset> {");
	catLines.push("    [");
	const primarySet = new Set(PRIMARY_PROVIDER_ORDER);
	for (const p of orderedProviders) {
		catLines.push("        ProviderPreset {");
		catLines.push(`            id: ${bloodStr(p.id)}, name: ${bloodStr(p.name)}, group: ${bloodStr(p.group)}, protocol: ${bloodStr(p.protocol)}`);
		catLines.push(`            api: ${bloodStr(p.api)}, default_base_url: ${bloodStr(p.baseUrl)}, auth_kind: ${bloodStr(p.authKind)}`);
		catLines.push(`            env_hint: ${bloodStr(p.envHint)}, thinking_format: ${bloodStr(p.thinkingFormat)}, native_dispatch: ${p.nativeDispatch ? "true" : "false"}, featured: ${primarySet.has(p.id) ? "true" : "false"}`);
		if (p.balanceUrl) {
			catLines.push(`            balance_url: ${bloodStr(p.balanceUrl)}, balance_format: ${bloodStr(p.balanceFormat)}`);
		}
		const cStr = formatCompatBlood(p.compat);
		if (cStr !== "ModelCompat {}") {
			catLines.push(`            compat: ${cStr}`);
		}
		catLines.push("        }");
	}
	catLines.push("    ]");
	catLines.push("}");
	catLines.push("");
	catLines.push("pub fn generated_catalog() -> Vec<ModelSpec> {");
	catLines.push("    [");
	for (const m of models) {
		const p = providersById.get(m.provider);
		const api = m.api || p?.api || "openai-completions";
		const protocol = legacyProtocolFor(m.provider, api);
		const vision = Array.isArray(m.input) && m.input.includes("image");
		const levels = (m.thinkingLevels || ["off"]).map(bloodStr).join(", ");
		const effCompat = m.compat || p?.compat || {};
		catLines.push("        ModelSpec {");
		catLines.push(`            id: ${bloodStr(m.id)}, name: ${bloodStr(m.name)}, provider: ${bloodStr(m.provider)}, protocol: ${bloodStr(protocol)}, api: ${bloodStr(api)}`);
		catLines.push(`            context_window: ${m.contextWindow}, max_output: ${m.maxTokens}, supports_vision: ${vision ? "true" : "false"}, supports_reasoning: ${m.reasoning ? "true" : "false"}`);
		catLines.push(`            thinking_levels: [${levels}], input_price_micros: ${usdToMicros(m.cost?.input)}, output_price_micros: ${usdToMicros(m.cost?.output)}`);
		const extraFields = [];
		const cr = usdToMicros(m.cost?.cacheRead);
		const cw = usdToMicros(m.cost?.cacheWrite);
		if (cr > 0) extraFields.push(`cache_read_micros: ${cr}`);
		if (cw > 0) extraFields.push(`cache_write_micros: ${cw}`);
		if (m.fastEligible) extraFields.push("fast_eligible: true");
		if (m.zdrSupported) extraFields.push("zdr_supported: true");
		if (m.isDefault) extraFields.push("is_default: true");
		if (m.baseUrl) extraFields.push(`base_url: ${bloodStr(m.baseUrl)}`);
		if (extraFields.length > 0) {
			catLines.push(`            ${extraFields.join(", ")}`);
		}
		const cStr = formatCompatBlood(effCompat);
		if (cStr !== "ModelCompat {}") {
			catLines.push(`            compat: ${cStr}`);
		}
		const tmStr = formatThinkingMapBlood(m.thinkingLevelMap);
		if (tmStr !== "ThinkingLevelMap {}") {
			catLines.push(`            thinking_level_map: ${tmStr}`);
		}
		catLines.push("        }");
	}
	catLines.push("    ]");
	catLines.push("}");
	catLines.push("");
	catLines.push("pub fn generated_https_hosts() -> Vec<str> {");
	catLines.push("    [");
	for (const host of sortedHosts) {
		catLines.push(`        ${bloodStr(host)}`);
	}
	catLines.push("    ]");
	catLines.push("}");
	catLines.push("");
	fs.writeFileSync(path.join(HERE, "generated_catalog.blood"), catLines.join("\n"), "utf8");

	// 3. Emit native/model/generated_allowlist.blood
	const allowLines = [];
	allowLines.push("// Auto-generated by native/providers/generate_pi_catalog.mjs");
	allowLines.push(`// Source: @earendil-works/pi-ai ${piVersion} built-in provider HTTPS hosts`);
	allowLines.push("// Do not edit manually.");
	allowLines.push("");
	allowLines.push("namespace model");
	allowLines.push("");
	allowLines.push("priv fn generated_builtin_https_host(url: str) -> bool {");
	sortedHosts.forEach((host, idx) => {
		const prefix = idx === 0 ? "    " : "        ";
		const suffix = idx === sortedHosts.length - 1 ? "" : " ||";
		allowLines.push(`${prefix}url.starts_with(${bloodStr(host)})${suffix}`);
	});
	allowLines.push("}");
	allowLines.push("");
	fs.writeFileSync(path.join(NATIVE_DIR, "model", "generated_allowlist.blood"), allowLines.join("\n"), "utf8");

	console.log(
		`Generated Pi ${piVersion} catalog: ${orderedProviders.length} providers, ${models.length} models, ${sortedHosts.length} HTTPS hosts.`,
	);
}

main();
