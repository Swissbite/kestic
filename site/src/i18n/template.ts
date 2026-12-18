// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

export type TemplatePart<K extends string> =
  | { readonly kind: "text"; readonly value: string }
  | { readonly kind: "token"; readonly key: K };

export function parseTemplate<K extends string>(
  template: string,
  allowedKeys: readonly K[],
): readonly TemplatePart<K>[] {
  const allowed = new Set<string>(allowedKeys);
  const seen = new Set<string>();
  const parts: TemplatePart<K>[] = [];
  const tokenRe = /\{([a-zA-Z0-9_]+)\}/g;
  let lastIndex = 0;

  for (const match of template.matchAll(tokenRe)) {
    const idx = match.index ?? 0;
    const key = match[1] ?? "";
    if (!allowed.has(key)) {
      throw new Error(`Unknown template placeholder "{${key}}" in: ${template}`);
    }
    if (idx > lastIndex) {
      const text = template.slice(lastIndex, idx);
      if (text.includes("{") || text.includes("}")) {
        throw new Error(`Malformed template placeholder in: ${template}`);
      }
      parts.push({ kind: "text", value: text });
    }
    seen.add(key);
    parts.push({ kind: "token", key: key as K });
    lastIndex = idx + match[0].length;
  }

  if (lastIndex < template.length) {
    const text = template.slice(lastIndex);
    if (text.includes("{") || text.includes("}")) {
      throw new Error(`Malformed template placeholder in: ${template}`);
    }
    parts.push({ kind: "text", value: text });
  }
  for (const expected of allowedKeys) {
    if (!seen.has(expected)) {
      throw new Error(`Missing template placeholder "{${expected}}" in: ${template}`);
    }
  }
  return parts;
}

export function extractTemplateTokens(template: string): string[] {
  return Array.from(template.matchAll(/\{([a-zA-Z0-9_]+)\}/g), (m) => m[1] ?? "");
}
