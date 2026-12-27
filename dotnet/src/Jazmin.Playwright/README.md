# Jazmin.Playwright

Renders a [JAZMIN](https://jazmin.smithsoft.co.za/) file's document to PDF or an image, in a
[Playwright](https://playwright.dev/dotnet/) browser (Chromium) you supply — the .NET companion to the JavaScript
library's `renderPdf` / `renderImage`. The page gets the viewer's `window.jazmin` API (`mode` `print`), answered from
the file, so a document renders the same in .NET, JavaScript and the viewer.

The browser is yours to launch, so this package depends on no browser at runtime.

```csharp
using Jazmin.Playwright;
using Microsoft.Playwright;

using var playwright = await Microsoft.Playwright.Playwright.CreateAsync();
await using var browser = await playwright.Chromium.LaunchAsync(new() { Channel = "chrome" }); // your own Chrome

byte[] pdf = await JazminDocument.RenderPdfAsync("report.jzm", browser,
    new JazminRenderOptions { Key = ownerKey });
await File.WriteAllBytesAsync("report.pdf", pdf);

byte[] png = await JazminDocument.RenderImageAsync("report.jzm", browser);
```

- **`RenderPdfAsync` / `RenderImageAsync`** open the file's document (its package `Entry` page, or `Entry` in the
  options), give it the viewer's `window.jazmin` API answered from the file, and return the PDF or image bytes. Only
  the package's files and its allowed origins are reachable; everything else is refused, in a browser context of its
  own.
- **Options** (`JazminRenderOptions`): `Key`/`Password`/`UnlockToken`/`Table` to open the file; `Entry`; `Filter`
  (JSON — the document sees only those rows) and `TableFilters`; `PdfDefaults`/`Pdf` (or `Viewport`/`Image`);
  `WaitFor` (`Ready`/`Load`); `TimeoutMs`; `OnReady`; `OnDownload`. Page settings follow the same precedence as the
  JavaScript library.
- **`JazminDocument.CheckPageSettings`** checks page settings from an untrusted place (a page's `savePdf`) as a
  writer checks `package.pdf`.

The `window.jazmin` source is the one shared file (`js/src/document-api.js`), embedded straight into this package, so
it is byte-for-byte what the JavaScript library and the viewer use.
