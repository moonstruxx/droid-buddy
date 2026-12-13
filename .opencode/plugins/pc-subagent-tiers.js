// pc-subagent-tiers — this repository's tier matrix and agent registry.
//
// OpenCode V2 plugin object API (an `.opencode/plugins/*.js` default export with
// an id and a setup function). Runs on every start; everything it writes is
// derived, gitignored, and rebuilt from the checked-in sources.
//
// Why this exists (beads droid_tui-tb3): a dispatch names an agent the way the
// plan skills annotate it — `rusty-engineer.build`. Two independent gates have
// to pass in *this* root before a worker starts:
//
//   1. The ACP backend has no `agent` option, so the dispatcher selects the
//      agent by setting the session `mode`. OpenCode only offers agents that can
//      run as a primary there, so a `mode: subagent` engineer is not a mode and
//      the dispatch is refused by name (and its tier base after it). Verified:
//      `mode: all` is selectable, `mode: subagent` and `hidden: true` are not.
//   2. Before the backend is spawned, acp-dispatcher resolves the model for the
//      requested id from `.opencode/.agent-registry.json`, then
//      `opencode-onboard*.json` `models.<tier>`, then the agent file's own
//      `model:` line. An id with none of the three is refused as unresolved.
//
// So every engineer is written `mode: all`, every tier variant pins its tier
// model, and the registry carries an entry for every id that exists here.
//
// Cost, stated plainly: `mode: all` also puts the specialists in the human
// agent picker beside build/plan. `hidden: true` would keep them out of the
// picker *and* out of the mode list, which is precisely the defect; the picker
// entry is the price of being dispatchable.
//
// Generated (never committed):
//   .opencode/agents/<engineer>.<tier>.md    one per engineer x configured tier
//   .opencode/agents/build.md, agents/plan.md
//   .opencode/.agent-registry.json
//
// Model source: `models.<plan|build|fast>` in `.opencode/harness.user.json`
// (user override) then `.opencode/harness.json` (team). Those are this
// repository's onboarding files; no `opencode-onboard*.json` is installed here.

import fs from "node:fs/promises";
import path from "node:path";

const TIERS = ["build", "fast", "plan"];
const ENGINEER_FILE = /^([\w-]+-engineer)\.md$/;
const VARIANT_FILE = /^([\w-]+-engineer)\.(build|fast|plan)\.md$/;
const MODEL_SOURCES = ["harness.user.json", "harness.json"];

const FULLSTACK_NAME = "fullstack-engineer";

// The two primaries a human picks. Both carry the fullstack body, so an edit to
// fullstack-engineer.md still reaches them. plan cannot edit the tree; bash
// stays allowed because the planning skills shell out to git and openspec.
const PRIMARIES = {
	build: {
		tier: "build",
		color: "primary",
		description:
			"Implement changes in this repository. Full write access, spawns specialist engineers for parallel work.",
		permission: null,
	},
	plan: {
		tier: "plan",
		color: "warning",
		description:
			"Explore and plan without touching the tree. Read-only: proposes work for build to carry out.",
		permission: { edit: "deny" },
	},
};

/**
 * Hue hashed from the name, fixed saturation and lightness. Mirrors
 * src/utils/agent-color.js in the CLI; the two must stay in step, because an
 * agent has to read the same in every project and two agents must never collide
 * by accident.
 */
function agentColor(name) {
	let h = 0x811c9dc5;
	for (let i = 0; i < name.length; i++) {
		h ^= name.charCodeAt(i);
		h = Math.imul(h, 0x01000193) >>> 0;
	}
	const hue = (h >>> 0) % 360;
	const sat = 0.68;
	const light = 0.52;
	const c = (1 - Math.abs(2 * light - 1)) * sat;
	const x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
	const m = light - c / 2;
	const [r, g, b] =
		hue < 60
			? [c, x, 0]
			: hue < 120
				? [x, c, 0]
				: hue < 180
					? [0, c, x]
					: hue < 240
						? [0, x, c]
						: hue < 300
							? [x, 0, c]
							: [c, 0, x];
	const toHex = (v) =>
		Math.round((v + m) * 255)
			.toString(16)
			.padStart(2, "0");
	const hex = `#${toHex(r)}${toHex(g)}${toHex(b)}`.toUpperCase();
	// Quoted: YAML reads an unquoted " #RRGGBB" (space before #) as a comment,
	// which parses color as null and fails the config schema.
	return `"${hex}"`;
}

function frontmatterOf(content) {
	const match = content.match(/^---\r?\n([\s\S]*?)\r?\n---/);
	return match ? { fm: match[1], body: content.slice(match[0].length) } : null;
}

function setLine(fm, key, value) {
	const pattern = new RegExp(`^${key}:.*$`, "m");
	return pattern.test(fm)
		? fm.replace(pattern, `${key}: ${value}`)
		: `${fm}\n${key}: ${value}`;
}

/**
 * Frontmatter rewritten for a dispatchable agent: primary-capable, and with no
 * stale `model:` on a template (the tier decides the model, and a template must
 * not silently pin one).
 */
function normalize(frontmatter, { stripModel }) {
	let fm = setLine(frontmatter, "mode", "all");
	if (stripModel)
		fm = fm.replace(/^model:[^\n]*\r?\n?/m, "").replace(/\n$/, "");
	return fm;
}

function buildVariant(templateContent, name, model) {
	const parts = frontmatterOf(templateContent);
	if (!parts) {
		return `---\nmode: all\nmodel: ${model}\ncolor: ${agentColor(name)}\n---\n\n${templateContent}`;
	}
	let fm = normalize(parts.fm, { stripModel: true });
	fm = setLine(fm, "model", model);
	// A variant inherits the template's colour; only an uncoloured engineer gets
	// a derived one, so the 38 picker entries stay tellable apart without
	// touching a single tracked file.
	if (!/^color:/m.test(fm)) fm = setLine(fm, "color", agentColor(name));
	return `---\n${fm}\n---${parts.body}`;
}

function buildPrimary(name, spec, fullstackContent, model) {
	const parts = frontmatterOf(fullstackContent);
	const body = (parts ? parts.body : fullstackContent).trim();
	const lines = ["---", `description: ${spec.description}`, "mode: primary"];
	if (model) lines.push(`model: ${model}`);
	lines.push(`color: ${spec.color}`, "permission:");
	lines.push(`  edit: ${spec.permission?.edit ?? "allow"}`);
	for (const key of [
		"bash",
		"read",
		"glob",
		"grep",
		"question",
		"todowrite",
		"task",
		"skill",
	])
		lines.push(`  ${key}: ${spec.permission?.[key] ?? "allow"}`);
	lines.push("---");
	return `${lines.join("\n")}\n\n${body}\n`;
}

function declaredModel(content) {
	const value = (frontmatterOf(content)?.fm ?? "").match(
		/^model:\s*(.+?)\s*$/m,
	)?.[1];
	return value ? value.trim() : null;
}

async function readJson(filePath) {
	try {
		return JSON.parse(await fs.readFile(filePath, "utf-8"));
	} catch {
		return null;
	}
}

async function writeIfChanged(filePath, content) {
	try {
		if ((await fs.readFile(filePath, "utf-8")) === content) return false;
	} catch {
		// missing: write it
	}
	const tmp = `${filePath}.tmp`;
	await fs.writeFile(tmp, content, "utf-8");
	await fs.rename(tmp, filePath);
	return true;
}

async function resolveModels(root) {
	const models = {};
	for (const tier of TIERS) models[tier] = null;
	for (const source of MODEL_SOURCES) {
		const json = await readJson(path.join(root, ".opencode", source));
		for (const tier of TIERS) {
			if (!models[tier] && typeof json?.models?.[tier] === "string")
				models[tier] = json.models[tier];
		}
	}
	return models;
}

/**
 * Write the tier matrix, refresh the engineer templates, and record every agent
 * in `.opencode/.agent-registry.json`. Returns a report; throws only on I/O that
 * the caller cannot ignore.
 */
export async function generateTiers({ root, log = () => {} }) {
	const agentsDir = path.join(root, ".opencode", "agents");
	const models = await resolveModels(root);
	const available = TIERS.filter((tier) => models[tier]);

	let entries;
	try {
		entries = await fs.readdir(agentsDir);
	} catch {
		log(`${agentsDir} is missing: nothing generated`);
		return { engineers: [], variants: [], models, registry: null };
	}

	const engineers = entries
		.filter((file) => ENGINEER_FILE.test(file))
		.map((file) => file.replace(/\.md$/, ""));
	const staleVariants = entries.filter((file) => VARIANT_FILE.test(file));

	// 1. Engineer templates: primary-capable, no pinned model, colored.
	const templates = new Map();
	for (const name of engineers) {
		const filePath = path.join(agentsDir, `${name}.md`);
		const raw = await fs.readFile(filePath, "utf-8");
		const parts = frontmatterOf(raw);
		const content = parts
			? `---\n${normalize(parts.fm, { stripModel: true })}\n---${parts.body}`
			: raw;
		if (content !== raw) {
			await writeIfChanged(filePath, content);
			log(`normalized ${name}.md (mode: all, model: removed)`);
		}
		templates.set(name, content);
	}

	// 2. Tier variants: one per engineer x configured tier.
	const written = [];
	const keep = new Set();
	for (const [name, content] of templates) {
		for (const tier of available) {
			const file = `${name}.${tier}.md`;
			await writeIfChanged(
				path.join(agentsDir, file),
				buildVariant(content, name, models[tier]),
			);
			keep.add(file);
			written.push({ file, agent: `${name}.${tier}`, model: models[tier] });
		}
	}
	for (const file of staleVariants) {
		if (keep.has(file)) continue;
		await fs.unlink(path.join(agentsDir, file)).catch(() => {});
		log(`removed stale ${file}`);
	}

	// 3. The two primaries, rebuilt from the fullstack body.
	const primaries = [];
	if (templates.has(FULLSTACK_NAME)) {
		for (const [name, spec] of Object.entries(PRIMARIES)) {
			const file = `${name}.md`;
			const model = models[spec.tier] ?? null;
			await writeIfChanged(
				path.join(agentsDir, file),
				buildPrimary(name, spec, templates.get(FULLSTACK_NAME), model),
			);
			primaries.push({ file, agent: name, model });
		}
	} else log(`${FULLSTACK_NAME}.md is missing: build and plan not generated`);

	// 4. Registry: every id a dispatch may name, with the model that applies.
	//    A base engineer is untiered, so it records `model: null` — the entry is
	//    what lets resolveAgentModel answer null instead of refusing the name.
	const agents = {};
	for (const primary of primaries)
		agents[primary.agent] = {
			model: primary.model,
			file: `.opencode/agents/${primary.file}`,
			mode: "primary",
		};
	for (const [name, content] of templates) {
		agents[name] = {
			model: declaredModel(content),
			file: `.opencode/agents/${name}.md`,
			mode: "all",
			tier: null,
		};
	}
	for (const variant of written) {
		agents[variant.agent] = {
			model: variant.model,
			file: `.opencode/agents/${variant.file}`,
			mode: "all",
			tier: variant.agent.split(".").pop(),
		};
	}
	const registryPath = path.join(root, ".opencode", ".agent-registry.json");
	await writeIfChanged(
		registryPath,
		`${JSON.stringify({ generatedAt: new Date().toISOString(), models, agents }, null, 2)}\n`,
	);

	log(
		`generated ${written.length} variant files (${templates.size} engineers x ${available.length} tiers) and ${Object.keys(agents).length} registry entries`,
	);
	return {
		engineers: [...templates.keys()],
		variants: written.map((v) => v.agent),
		models,
		registry: Object.keys(agents),
	};
}

export default {
	id: "pc-subagent-tiers",
	async setup(ctx) {
		const root = ctx?.location?.directory ?? process.cwd();
		try {
			await generateTiers({
				root,
				log: (message) => console.error(`[pc-subagent-tiers] ${message}`),
			});
			// New files are picked up by the agent watcher; reload so the mode list a
			// dispatch selects from already contains them at this start.
			if (typeof ctx?.agent?.reload === "function") await ctx.agent.reload();
		} catch (error) {
			// A generation failure must not take the server down: the next start retries.
			console.error(`[pc-subagent-tiers] Error: ${error?.message ?? error}`);
		}
	},
};
