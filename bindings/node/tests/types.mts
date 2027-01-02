import {
  Document,
  convert,
  convertAsync,
  convertWithLog,
  convertWithLogAsync,
  diff,
  diffAsync,
  extract,
  lint,
  lintAsync,
  loadWeavon,
  type ConvertOptions,
  type ConvertWithLogResult,
  type DiffCallOptions,
  type DiffOptions,
  type ExtractResult,
  type FilterFunction,
  type LintCallOptions,
  type LintFinding,
  type NativeConvertOptions,
  type PandocDocument,
  type Sync,
} from "weavon";

type Assert<T extends true> = T;
type Exact<A, B> =
  (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;

export async function checkTypes(
  source: URL,
  options: LintCallOptions,
  dynamicFormat: string,
  mixedFormat: "html" | "pdf",
  binaryUnion: "pdf" | "docx",
  convertOpts: Sync<ConvertOptions>,
  nativeOpts: Sync<NativeConvertOptions>,
  diffOpts: Sync<DiffCallOptions>,
  fullDiffOpts: Sync<DiffOptions>,
) {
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

  const html = convert("# Hi", { to: "html" });
  const mdExt = convert({ input: "# Hi", to: "markdown+smart" });
  const pdf = convert("# Hi", { to: "pdf" });
  const docx = convert({ input: "# Hi", to: "docx" });
  const epub = convert("# Hi", { to: "epub" });
  const odt = convert("# Hi", { to: "odt" });
  const pptx = convert("# Hi", { to: "pptx" });
  const xlsx = convert("# Hi", { to: "xlsx" });
  const pdfUpper = convert("# Hi", { to: "PDF" });
  const docxExt = convert("# Hi", { to: "docx+empty_paragraphs" });
  const dynOut = convert("# Hi", { to: dynamicFormat });
  const mixedOut = convert("# Hi", { to: mixedFormat });
  const binUnionOut = convert("# Hi", { to: binaryUnion });
  const optsOut = convert(convertOpts);
  const nativeOut = convert("# Hi", nativeOpts);

  const htmlAsync = await convertAsync("# Hi", { to: "html" });
  const pdfAsync = await convertAsync({ input: "# Hi", to: "pdf" });
  const dynAsync = await convertAsync("# Hi", { to: dynamicFormat });

  const htmlLog = convertWithLog("# Hi", { to: "html" });
  const pdfLog = convertWithLog({ input: "# Hi", to: "pdf" });
  const dynLog = convertWithLog("# Hi", { to: dynamicFormat });
  const htmlLogAsync = await convertWithLogAsync("# Hi", { to: "html" });
  const pdfLogAsync = await convertWithLogAsync({ input: "# Hi", to: "pdf" });
  const dynLogAsync = await convertWithLogAsync("# Hi", { to: dynamicFormat });

  const docHtml = document.toFormat("html");
  const docPdf = document.toFormat("pdf");
  const docDyn = document.toFormat(dynamicFormat);

  const diffDefault = diff("old", "new");
  const diffHtml = diff("old", "new", { to: "html", author: "Ann" });
  const diffOptsOnly = diff({ old: "old", new: "new" });
  const diffPdf = diff("old", "new", { to: "pdf" });
  const diffDocx = diff({ old: "old", new: "new", to: "docx" });
  const diffDyn = diff("old", "new", diffOpts);
  const diffFullDyn = diff(fullDiffOpts);

  const diffDefaultAsync = await diffAsync("old", "new");
  const diffHtmlAsync = await diffAsync("old", "new", { to: "markdown" });
  const diffPdfAsync = await diffAsync("old", "new", { to: "pdf" });
  const diffDocxAsync = await diffAsync({ old: "old", new: "new", to: "docx" });
  const diffDynAsync = await diffAsync("old", "new", diffOpts);

  const filter: FilterFunction = (doc, scope) => {
    const _docCheck: Assert<Exact<typeof doc, PandocDocument>> = true;
    void _docCheck;
    return { ...doc, blocks: scope.to === "html" ? doc.blocks : [] };
  };
  const filteredHtml = convert("# Hi", { to: "html", filters: [filter] });
  const inlineFilteredHtml = convert("# Hi", {
    to: "html",
    filters: [
      (doc, scope) => {
        const _inlineDocCheck: Assert<Exact<typeof doc, PandocDocument>> = true;
        void _inlineDocCheck;
        return { ...doc, blocks: scope.to === "html" ? doc.blocks : [] };
      },
    ],
  });
  const clientFilteredHtml = await client.convertAsync({ input: "# Hi", to: "html", filters: [filter] });

  const annotatedHtml: string = convert("x", { to: "html" });
  const annotatedPdf: Buffer = await convertAsync({ input: "x", to: "pdf" });
  const annotatedLogHtml: ConvertWithLogResult<string> = convertWithLog("x", { to: "html" });
  const annotatedLogPdf: ConvertWithLogResult<Buffer> = await convertWithLogAsync({ input: "x", to: "pdf" });
  function returnHtml(): string {
    return convert("x", { to: "html" });
  }
  const parsedJson: unknown = JSON.parse(convert("x", { to: "json" }));
  const mappedHtml = ["a"].map((s) => convert(s, { to: "html" }));
  const extracted: ExtractResult = extract("x");
  const extractWarnings = extracted.warnings;
  const findingSchema = findings[0]?.schema_version;
  const findingAddress = findings[0]?.address;
  const findingFix = findings[0]?.fix;
  void [
    annotatedHtml,
    annotatedPdf,
    annotatedLogHtml,
    annotatedLogPdf,
    returnHtml,
    parsedJson,
    findingSchema,
    findingAddress,
    findingFix,
  ];

  const _checks: [
    Assert<Exact<typeof html, string>>,
    Assert<Exact<typeof mdExt, string>>,
    Assert<Exact<typeof pdf, Buffer>>,
    Assert<Exact<typeof docx, Buffer>>,
    Assert<Exact<typeof epub, Buffer>>,
    Assert<Exact<typeof odt, Buffer>>,
    Assert<Exact<typeof pptx, Buffer>>,
    Assert<Exact<typeof xlsx, Buffer>>,
    Assert<Exact<typeof pdfUpper, Buffer>>,
    Assert<Exact<typeof docxExt, Buffer>>,
    Assert<Exact<typeof dynOut, string | Buffer>>,
    Assert<Exact<typeof mixedOut, string | Buffer>>,
    Assert<Exact<typeof binUnionOut, Buffer>>,
    Assert<Exact<typeof optsOut, string | Buffer>>,
    Assert<Exact<typeof nativeOut, string | Buffer>>,
    Assert<Exact<typeof htmlAsync, string>>,
    Assert<Exact<typeof pdfAsync, Buffer>>,
    Assert<Exact<typeof dynAsync, string | Buffer>>,
    Assert<Exact<typeof htmlLog.output, string>>,
    Assert<Exact<typeof pdfLog.output, Buffer>>,
    Assert<Exact<typeof dynLog.output, string | Buffer>>,
    Assert<Exact<typeof htmlLogAsync.output, string>>,
    Assert<Exact<typeof pdfLogAsync.output, Buffer>>,
    Assert<Exact<typeof dynLogAsync.output, string | Buffer>>,
    Assert<Exact<typeof docHtml, string>>,
    Assert<Exact<typeof docPdf, Buffer>>,
    Assert<Exact<typeof docDyn, string | Buffer>>,
    Assert<Exact<typeof diffDefault, string>>,
    Assert<Exact<typeof diffHtml, string>>,
    Assert<Exact<typeof diffOptsOnly, string>>,
    Assert<Exact<typeof diffPdf, Uint8Array>>,
    Assert<Exact<typeof diffDocx, Uint8Array>>,
    Assert<Exact<typeof diffDyn, string | Uint8Array>>,
    Assert<Exact<typeof diffFullDyn, string | Uint8Array>>,
    Assert<Exact<typeof diffDefaultAsync, string>>,
    Assert<Exact<typeof diffHtmlAsync, string>>,
    Assert<Exact<typeof diffPdfAsync, Uint8Array>>,
    Assert<Exact<typeof diffDocxAsync, Uint8Array>>,
    Assert<Exact<typeof diffDynAsync, string | Uint8Array>>,
    Assert<Exact<typeof filteredHtml, string>>,
    Assert<Exact<typeof inlineFilteredHtml, string>>,
    Assert<Exact<typeof clientFilteredHtml, string>>,
    Assert<Exact<typeof mappedHtml, string[]>>,
    Assert<Exact<typeof extractWarnings, Array<{ code: string; message: string }> | undefined>>,
    Assert<Exact<Parameters<FilterFunction>[0], PandocDocument>>,
  ] = [
    true, true, true, true, true, true, true, true, true, true,
    true, true, true, true, true, true, true, true, true, true,
    true, true, true, true, true, true, true, true, true, true,
    true, true, true, true, true, true, true, true, true, true,
    true, true, true, true, true,
  ];
  void _checks;

  if (typeof docReport === "string") return docReport.trim();
  if (typeof sync === "string") return sync.trim();
  if (typeof asyncReport === "string") return asyncReport.trim();
  return [findings, report, sarif, defaultFindings, html, pdf, filteredHtml];
}
