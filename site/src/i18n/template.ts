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
      parts.push({ kind: "text", value: template.slice(lastIndex, idx) });
    }
    parts.push({ kind: "token", key: key as K });
    lastIndex = idx + match[0].length;
  }

  if (lastIndex < template.length) {
    parts.push({ kind: "text", value: template.slice(lastIndex) });
  }
  return parts;
}

export function extractTemplateTokens(template: string): string[] {
  return Array.from(template.matchAll(/\{([a-zA-Z0-9_]+)\}/g), (m) => m[1] ?? "");
}
