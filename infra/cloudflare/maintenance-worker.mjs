const notice = `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Ferry FYI maintenance</title>
<main>
  <h1>Ferry FYI is temporarily unavailable</h1>
  <p>We’re doing scheduled maintenance. Please try again shortly.</p>
</main>`;

export default {
  // respond at the edge even when the origin is stopped
  fetch(request) {
    return new Response(request.method === "HEAD" ? null : notice, {
      status: 503,
      headers: {
        "Cache-Control": "no-store",
        "Content-Security-Policy":
          "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
        "Content-Type": "text/html; charset=utf-8",
        "Retry-After": "300",
        "X-Content-Type-Options": "nosniff",
        "X-Robots-Tag": "noindex",
        "CDN-Cache-Control": "no-store",
      },
    });
  },
};
