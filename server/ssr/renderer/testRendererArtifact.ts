import React from "react";
import {
  PUBLIC_SSR_RENDERER_ARTIFACT_VERSION,
  type PublicSsrRenderDocumentInput,
  type PublicSsrRenderDocumentResult,
} from "shared/contracts/ssrRenderer";

import { renderPublicSsrDocument as renderDocument } from "../document";

/** Exercises the real pure React stream and document assembly without app boot. */
export const renderPublicSsrDocument = ({
  renderedAt,
  requestUrl,
  seoBaseUrl,
  seoHost,
  seoPathname,
  snapshot,
  template,
}: PublicSsrRenderDocumentInput): Promise<PublicSsrRenderDocumentResult> =>
  renderDocument({
    context: {
      clock: () => renderedAt,
      platform: "web",
      requestUrl,
      runtime: "server",
      seoBaseUrl,
      seoHost,
      seoPathname,
    },
    entry: {
      createServerApp: ({ snapshot: validatedSnapshot }) =>
        React.createElement(
          "main",
          { "data-render-path": "pure-node" },
          `Rendered ${validatedSnapshot.canonicalPath}`
        ),
    },
    snapshot,
    template,
  });

export const artifactVersion = PUBLIC_SSR_RENDERER_ARTIFACT_VERSION;
