# Jazmin.AspNetCore

ASP.NET Core endpoints for [JAZMIN](https://github.com/SmithSoft-Studios/JAZMIN) (`.jzm`) files,
written by the .NET ([`Jazmin`](https://www.nuget.org/packages/Jazmin)), JavaScript
([`@smithsoft-studios/jazmin`](https://www.npmjs.com/package/@smithsoft-studios/jazmin)), Python
([`jazmin`](https://pypi.org/project/jazmin/)) or Java ([`za.co.smithsoft:jazmin`](https://central.sonatype.com/artifact/za.co.smithsoft/jazmin)) library.

**[Website](https://jazmin.smithsoft.co.za/)** · **[Try it in your browser](https://jazmin.smithsoft.co.za/#playground)** · **[Demos](https://jazmin.smithsoft.co.za/demos.html)** ·
**[Developers](https://jazmin.smithsoft.co.za/developers.html)** · **[JAZMIN Scout for VS Code](https://jazmin.smithsoft.co.za/scout.html)**

```csharp
using Jazmin;
using Jazmin.AspNetCore;

var app = WebApplication.Create(args);

// /docs/42/invoices/2026-03.pdf serves that embedded file of statements/42.jzm, read with this person's access key.
app.MapJazminFiles("/docs/{id}", async context =>
{
    var id = (string)context.Request.RouteValues["id"]!;
    var key = await keys.AccessKeyFor(context.User, id);   // your lookup; null: 404
    return key is null ? null : new JazminFileSource($"statements/{id}.jzm", new JazminReadOptions { AccessKey = key });
}).RequireAuthorization();

app.Run();
```

- **Only what the key can see** is served: other files answer 404, as if absent. A key that cannot open the file
  (wrong, expired, revoked) answers 403.
- **Byte ranges** are read from the blocks they fall in, so videos stream and seek without reading the whole file.
- **ETags** are the files' SHA-256: an unchanged file answers 304.
- **Pages and SVG are sandboxed** with the JAZMIN viewer's document policy, so a stored page cannot act as your site.
  To show a file's document, open the `.jzm` in the JAZMIN viewer.
- **Another host** (Blazor, a plain `HttpListener`, request interception): `DocumentPolicy.For(reader.Package, self)`
  in the core `Jazmin` package returns the same policy string, and `DocumentPolicy.Sandbox` the sandbox directive,
  without this package.

See the [user guide](https://github.com/SmithSoft-Studios/JAZMIN/blob/main/docs/USER-GUIDE.md), section 19.
