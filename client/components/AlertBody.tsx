/* eslint prettier/prettier: ["error", { "trailingComma": "none" }] */
import clsx from "clsx";
import React, { type ReactElement, type ReactNode } from "react";

// reject syntax the url parser would silently repair
const isAlertUrl = (value: string): boolean => {
  const authority = /^https?:\/\/([^/?#\s\\<>]+)(?:[/?#][^\s\\<>[\]]*)?$/i.exec(
    value
  )?.[1];
  // eslint-disable-next-line no-control-regex -- reject raw controls before url parsing
  const hasControl = /[\x00-\x1f\x7f]/.test(value);
  // allow one authority delimiter and brackets only around an ipv6 host
  if (
    hasControl ||
    !authority ||
    authority.indexOf("@") !== authority.lastIndexOf("@") ||
    (/\[|\]/.test(authority) &&
      !/^(?:[^@[\]]*@)?\[[\da-f:.]+\](?::\d*)?$/i.test(authority))
  ) {
    return false;
  }
  try {
    new URL(value);
    return true;
  } catch {
    return false;
  }
};

// consider complete bracket pairs so nested tokens cannot expose inner links
const renderAlertText = (
  text: string,
  brackets: { depth: number }
): ReactNode[] => {
  const content: ReactNode[] = [];
  let tokenStart: number | undefined;
  let textStart = 0;
  // scan delimiters once while retaining all text between accepted tokens
  for (const { 0: bracket, index } of text.matchAll(/\[|\]/g)) {
    // mark the opening bracket of an outer token
    if (bracket === "[") {
      // keep the same start for nested brackets
      if (brackets.depth === 0) {
        tokenStart = index;
      }
      brackets.depth++;
      continue;
    }
    // ignore unmatched closing brackets
    if (brackets.depth === 0) {
      continue;
    }
    brackets.depth--;
    // validate only complete tokens that started in this fragment
    if (brackets.depth > 0 || tokenStart === undefined) {
      continue;
    }
    const url = text.slice(tokenStart + 1, index);
    // preserve invalid tokens as part of the surrounding text
    if (!isAlertUrl(url)) {
      continue;
    }
    content.push(
      text.slice(textStart, tokenStart),
      <a
        className="text-blue-dark underline dark:text-[#b8e4f0]"
        href={url}
        key={tokenStart}
      >
        {url}
      </a>
    );
    textStart = index + 1;
  }
  content.push(text.slice(textStart));
  return content;
};

// group consecutive asterisk lines into lists and preserve prose line breaks
export const AlertBody = ({
  className,
  text
}: {
  className?: string;
  text: string;
}): ReactElement => {
  const blocks: { bullet: boolean; lines: string[]; start: number }[] = [];
  text.split(/\r\n?|\n/).forEach(
    // collect runs of lines with the same formatting
    (line, index) => {
      const item = /^\s*\*\s+(\S.*)$/.exec(line);
      const bullet = item !== null;
      const content = item?.[1] ?? line;
      const previous = blocks.at(-1);
      // start a block whenever its line type changes
      if (previous?.bullet === bullet) {
        previous.lines.push(content);
      } else {
        blocks.push({ bullet, lines: [content], start: index });
      }
    }
  );

  const bodyClassName = clsx("whitespace-pre-line break-words", className);
  // retain bracket depth across prose and bullet fragments in this body
  const brackets = { depth: 0 };
  // keep prose-only alerts in a single paragraph
  if (blocks.length === 1 && !blocks[0].bullet) {
    return <p className={bodyClassName}>{renderAlertText(text, brackets)}</p>;
  }

  return (
    <div className={bodyClassName}>
      {blocks.map(
        // render actual list items and keep multiline prose together
        ({ bullet, lines, start }) =>
          bullet ? (
            <ul
              className="my-2 list-disc pl-5 first:mt-0 last:mb-0"
              key={start}
            >
              {lines.map(
                // apply the same link formatting inside lists
                (line, index) => (
                  <li key={start + index}>{renderAlertText(line, brackets)}</li>
                )
              )}
            </ul>
          ) : (
            <p key={start}>{renderAlertText(lines.join("\n"), brackets)}</p>
          )
      )}
    </div>
  );
};
