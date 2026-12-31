// @vitest-environment jsdom

import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { TicketEmailInstructions } from "../../client/components/TicketEmailInstructions";

// distinguish disabled setup from an activated inbox
describe("ticket email instructions", () => {
  // do not advertise unqualified delivery changes
  it("keeps shared-address instructions disabled by default", () => {
    const html = renderToStaticMarkup(
      <TicketEmailInstructions available={false} />
    );
    expect(html).toContain("Email import is not active yet");
    expect(html).not.toContain("tickets@ferry.fyi");
    expect(html).not.toContain("<details");
  });

  // preserve both attribution rules and deferred recovery
  it("explains verified billing and forwarding accounts once available", () => {
    const html = renderToStaticMarkup(
      <TicketEmailInstructions available development={false} />
    );
    expect(html).toContain("tickets@ferry.fyi");
    expect(html).toContain(
      "keeping your own customer or billing email unchanged"
    );
    expect(html).toContain("after you sign up and verify");
    expect(html).toContain("forwarding sender’s account");
    expect(html).toContain("multiple pages and attachments");
    expect(html).toContain("PDFs that do not allow printing");
    expect(html).toContain("we send a status email with next steps");
    expect(html).toContain("you do not need to forward them again");
  });

  // keep development imports distinct from a customer delivery promise
  it("does not suggest changing wave2go delivery while dev sending is off", () => {
    const html = renderToStaticMarkup(
      <TicketEmailInstructions available development />
    );
    expect(html).toContain("Development import is enabled");
    expect(html).toContain("disabled in dev");
    expect(html).toContain("imported only in development");
    expect(html).not.toContain(
      "choose <strong>tickets@ferry.fyi</strong> as the ticket"
    );
    expect(html).not.toContain("forward the original receipt");
    expect(html).not.toContain("we send a status email");
  });
});
