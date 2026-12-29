import { Document, lint, lintAsync, loadWeavon, type LintFinding, type LintCallOptions } from "weavon";

export async function checkTypes(source: URL, options: LintCallOptions) {
  const client = await loadWeavon(Promise.resolve(source));
  const findings: LintFinding[] = lint("text");
  const report: string = await lintAsync({ input: "text", format: "human" });
  const sarif: Record<string, unknown> = lint("text", { format: "sarif" });
  const document = Document.parse("text");
  const defaultFindings: LintFinding[] = document.lint();
  const dynamic = { input: "text", ...options };
  const docReport = document.lint({ format: options.format });
  const sync = client.lint(dynamic);
  const asyncReport = await client.lintAsync(dynamic);
  if (typeof docReport === "string") return docReport.trim();
  if (typeof sync === "string") return sync.trim();
  if (typeof asyncReport === "string") return asyncReport.trim();
  return [findings, report, sarif, defaultFindings];
}
