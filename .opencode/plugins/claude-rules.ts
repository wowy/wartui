import { readdirSync, readFileSync } from "node:fs"
import { relative, resolve } from "node:path"
import { Plugin } from "@opencode/plugin"

interface Rule {
  readonly name: string
  readonly matchers: readonly RegExp[]
  readonly body: string
}

const FILE_TOOLS = new Set(["read", "edit", "write", "patch"])

function globToRegExp(glob: string): RegExp {
  const normalized = glob.replaceAll("\\", "/").replace(/^\.\//, "")
  let source = "^"
  for (let i = 0; i < normalized.length; i++) {
    const ch = normalized[i]
    if (ch === "*") {
      if (normalized[i + 1] === "*") {
        if (normalized[i + 2] === "/") {
          source += "(?:.*/)?"
          i += 2
        } else {
          source += ".*"
          i += 1
        }
      } else {
        source += "[^/]*"
      }
    } else if (ch === "?") {
      source += "[^/]"
    } else if (/[.+^${}()|[\]\\]/.test(ch)) {
      source += "\\" + ch
    } else {
      source += ch
    }
  }
  source += "$"
  return new RegExp(source)
}

function parseRule(name: string, raw: string): Rule | undefined {
  const match = raw.match(/^---\r?\n([\s\S]*?)\r?\n---\r?\n([\s\S]*)$/)
  if (!match) return undefined

  const [, frontmatter, body] = match
  const patterns: string[] = []
  let inPaths = false

  for (const line of frontmatter.split(/\r?\n/)) {
    if (/^paths:\s*$/.test(line)) {
      inPaths = true
      continue
    }
    if (!inPaths) continue
    const item = line.match(/^\s*-\s*(.+?)\s*$/)
    if (!item) {
      if (/^\S/.test(line)) inPaths = false
      continue
    }
    patterns.push(item[1].replace(/^(["'])(.*)\1$/, "$2"))
  }

  if (patterns.length === 0) return undefined
  return {
    name,
    matchers: patterns.map(globToRegExp),
    body: body.trim(),
  }
}

function loadRules(root: string): readonly Rule[] {
  const rulesDir = resolve(root, ".claude/rules")
  let entries: string[]
  try {
    entries = readdirSync(rulesDir).filter((file) => file.endsWith(".md")).sort()
  } catch {
    return []
  }

  const rules: Rule[] = []
  for (const file of entries) {
    try {
      const rule = parseRule(file, readFileSync(resolve(rulesDir, file), "utf8"))
      if (rule) rules.push(rule)
    } catch {
      // Skip unreadable rule files.
    }
  }
  return rules
}

function extractPaths(input: unknown): string[] {
  if (!input || typeof input !== "object") return []
  const record = input as Record<string, unknown>
  const paths: string[] = []

  if (typeof record.path === "string") paths.push(record.path)
  if (typeof record.filePath === "string") paths.push(record.filePath)

  if (typeof record.patchText === "string") {
    for (const line of record.patchText.split(/\r?\n/)) {
      const match = line.match(/^\*\*\* (?:Update|Add|Delete) File:\s*(.+?)\s*$/)
      if (match) paths.push(match[1])
    }
  }

  return paths
}

function toRepoRelative(root: string, target: string): string | undefined {
  const rel = relative(root, resolve(root, target)).replaceAll("\\", "/")
  if (!rel || rel.startsWith("../") || rel === "..") return undefined
  return rel
}

function ruleKey(name: string): string {
  return `claude-rule.${name.toLowerCase().replace(/[^a-z0-9._-]/g, "-")}`
}

export default Plugin.define({
  id: "wartui.claude-rules",
  async setup(ctx) {
    const root = ctx.location.directory
    const rules = loadRules(root)
    if (rules.length === 0) return

    const injected = new Map<string, Set<string>>()

    const reg = await ctx.tool.hook("execute.before", async (event) => {
      if (!FILE_TOOLS.has(event.tool)) return
      const sessionID = (event as { sessionID?: string }).sessionID
      if (!sessionID) return

      let seen = injected.get(sessionID)
      if (!seen) {
        seen = new Set<string>()
        injected.set(sessionID, seen)
      }

      for (const target of extractPaths(event.input)) {
        const rel = toRepoRelative(root, target)
        if (!rel) continue

        for (const rule of rules) {
          if (seen.has(rule.name)) continue
          if (!rule.matchers.some((matcher) => matcher.test(rel))) continue

          seen.add(rule.name)
          try {
            await ctx.session.instructions.entry.put({
              sessionID,
              key: ruleKey(rule.name),
              value: rule.body,
            })
          } catch (error) {
            seen.delete(rule.name)
            console.warn(`wartui.claude-rules: failed to inject ${rule.name}`, error)
          }
        }
      }
    })

    return () => {
      void reg.dispose()
      injected.clear()
    }
  },
})
