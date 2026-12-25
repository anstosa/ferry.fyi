import React, { type ReactElement } from "react";

import PdfIcon from "~/static/images/icons/solid/file-pdf.svg";
import ImageIcon from "~/static/images/icons/solid/image.svg";

// show both supported file types at the same icon scale
export const TicketUploadIcon = (): ReactElement => (
  <span aria-hidden="true" className="inline-flex items-center gap-[0.25em]">
    <ImageIcon className="h-[1em] w-[1em] shrink-0" />
    <PdfIcon className="h-[1em] w-[1em] shrink-0" />
  </span>
);
