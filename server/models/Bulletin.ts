import { convert } from "html-to-text";
import { DateTime } from "luxon";
import { Op, UniqueConstraintError } from "sequelize";
import {
  Bulletin as BulletinClass,
  Level,
  SortedLevels,
} from "shared/contracts/bulletins";
import TERMINAL_DATA_OVERRIDES from "shared/data/terminals.json";
// prettier-ignore
import {
  classifyBulletinLevel,
  isSuppressedBulletin,
  isWaitTimeBulletin
} from "shared/lib/bulletins";
import {
  getPublicSsrHostProfile,
  getStaticPublicSsrTerminalSlug,
} from "shared/lib/ssrRouteMatch";

import type { SubscribedTerminalPushInput } from "~/lib/pushSubscriptions";

import { CacheableModel } from "./CacheableModel";
import { PersistedBulletin } from "./PersistedBulletin";
import { Terminal } from "./Terminal";

const startupTime = DateTime.now().toUnixInteger();
const ROUTE_MATCH = /^([\w/]+)\s*-\s*/;
const SOURCE_LABEL_MATCH = /^(?:alert|correction|update)\s*-\s*/i;
const SOURCE_ROUTE_ALIASES = new Set(
  Object.values(TERMINAL_DATA_OVERRIDES).flatMap(({ aliases }) => aliases)
);

// recognize provider route labels through the shipping terminal catalog
const sourceRouteMatch = (title: string): RegExpMatchArray | null => {
  const match = title.match(ROUTE_MATCH);
  // leave titles with no recognized route segment intact
  if (!match) {
    return null;
  }
  const route = match[1].toLowerCase();
  return route === "all" ||
    route.split("/").some((alias) => SOURCE_ROUTE_ALIASES.has(alias))
    ? match
    : null;
};

interface NormalizedBulletinInput extends BulletinInput {
  bodyText: string;
  id: string;
  ignoreAll: boolean;
  level: Level;
  title: string;
}

export type BulletinInput = Omit<
  BulletinClass,
  "bodyText" | "level" | "routePrefix"
> & {
  bodyText?: string;
};

export class Bulletin extends CacheableModel implements BulletinClass {
  static cacheKey = "bulletins";
  static index = "id";

  level!: Level;
  rawTitle!: string;
  date!: number;
  bodyHTML!: string;
  bodyText!: string;
  id!: string;
  ignoreAll!: boolean;
  terminalId!: string;
  title!: string;
  url?: string;

  // build the public cache model without admitting provider work
  constructor(data: BulletinInput) {
    const normalizedData = Bulletin.normalizeInput(data);
    super(normalizedData);
    this.rawTitle = data.title;
  }

  // normalize bulletin input
  static normalizeInput(data: BulletinInput): NormalizedBulletinInput {
    const id = Bulletin.generateIndex(data);
    const bodyText =
      data.bodyText || convert(data.bodyHTML, { wordwrap: false });
    const title = Bulletin.normalizeTitle(data.title);
    const level = classifyBulletinLevel({ ...data, bodyText });
    const ignoreAll = isSuppressedBulletin({ ...data, bodyText, title });
    return {
      ...data,
      bodyText,
      id,
      ignoreAll,
      level,
      title,
      url: Bulletin.normalizeUrl(data),
    };
  }

  // repair bundled and persisted own-site numeric landing links
  static normalizeUrl({ terminalId, url }: BulletinInput): string | undefined {
    const slug = getStaticPublicSsrTerminalSlug(terminalId);
    // preserve absent links and unknown terminals
    if (!slug || !url) {
      return url;
    }
    try {
      const parsed = new URL(url, "https://ferry.fyi");
      // leave provider links and other destinations untouched
      if (
        getPublicSsrHostProfile(parsed.hostname) !== "ferry.fyi" ||
        parsed.pathname !== `/${terminalId}/alerts`
      ) {
        return url;
      }
      parsed.pathname = `/${slug}/alerts`;
      return url.startsWith("/") && !url.startsWith("//")
        ? `${parsed.pathname}${parsed.search}${parsed.hash}`
        : parsed.href;
    } catch {
      // preserve malformed upstream links without breaking bulletin parsing
      return url;
    }
  }

  // get or update cached bulletin
  static getOrUpdate(index: string, data: BulletinInput): [Bulletin, boolean] {
    const [bulletin, wasCreated] = Bulletin.getOrCreate(index, data);
    // existing bulletin guard
    if (!wasCreated) {
      bulletin.update(Bulletin.normalizeInput(data));
      bulletin.rawTitle = data.title;
      bulletin.save();
    }
    return [bulletin, wasCreated];
  }

  // persist active bulletin
  async persistActive(seenAt: number): Promise<void> {
    const existingBulletin = await PersistedBulletin.findByPk(this.id);
    const data = {
      bodyHTML: this.bodyHTML,
      bodyText: this.bodyText,
      date: this.date,
      ignoreAll: this.ignoreAll,
      inactiveAt: null,
      lastSeenAt: seenAt,
      level: this.level,
      rawTitle: this.rawTitle,
      terminalId: this.terminalId,
      title: this.title,
      url: this.url ?? null,
    };
    // existing row guard
    if (existingBulletin) {
      await existingBulletin.update(data);
      return;
    }
    // create new row first
    try {
      await PersistedBulletin.create({
        ...data,
        firstSeenAt: seenAt,
        id: this.id,
      });
    } catch (error) {
      // duplicate insert race
      if (error instanceof UniqueConstraintError) {
        await PersistedBulletin.update(data, { where: { id: this.id } });
        return;
      }
      throw error;
    }
  }

  // mark missing terminal bulletins inactive
  static async markInactiveForTerminal(
    terminalId: string,
    activeIds: string[],
    inactiveAt: number
  ): Promise<void> {
    const idFilter =
      activeIds.length > 0 ? { id: { [Op.notIn]: activeIds } } : {};
    await PersistedBulletin.update(
      { inactiveAt },
      {
        where: {
          ...idFilter,
          inactiveAt: null,
          terminalId,
        },
      }
    );
  }

  // capture fixed notification content independently from public cache creation
  notificationCandidate(): SubscribedTerminalPushInput | undefined {
    // ignore old bulletins
    if (this.date < startupTime) {
      // don't send pushes for old bulletins
      return;
    }

    // preserve the high urgency filter
    if (this.level !== Level.HIGH) {
      // don't send pushes for less important bulletins
      return;
    }
    // exclude app-managed alerts
    if (this.ignoreAll) {
      // app-managed alerts
      return;
    }
    return {
      channel: isWaitTimeBulletin(this) ? "wait-times" : "service-alerts",
      data: {
        title: `${
          this.routePrefix === "All" ? "" : `[${this.routePrefix}] `
        }${this.title}`,
        body: this.bodyText,
        date: String(this.date),
        ...(this.url ? { url: this.url } : {}),
        terminalId: this.terminalId,
      },
      terminalIds: [this.terminalId],
    };
  }

  static sort = (bulletins: Bulletin[]): Bulletin[] =>
    bulletins.sort((a, b) => {
      if (a.level === b.level) {
        return b.date - a.date;
      }
      return SortedLevels.indexOf(b.level) - SortedLevels.indexOf(a.level);
    });

  // resolve metadata only for an admitted provider route label
  static getRoutePrefix = (rawTitle: string): string => {
    const rawRoute = sourceRouteMatch(rawTitle)?.[1];
    // a global label does not refer to a terminal
    if (!rawRoute || rawRoute.toLowerCase() === "all") {
      return "All";
    }
    const abbreviations = rawRoute
      .split("/")
      .map((alias) => Terminal.getByAlias(alias)?.abbreviation)
      .filter(Boolean)
      .join("/");
    return abbreviations || "All";
  };

  get routePrefix(): string {
    return Bulletin.getRoutePrefix(this.rawTitle);
  }

  /** Serialize bundled seed data that has not yet been refreshed from WSF. */
  static serializeInput = (data: BulletinInput): BulletinClass => {
    const normalized = Bulletin.normalizeInput(data);
    return {
      bodyHTML: normalized.bodyHTML,
      bodyText: normalized.bodyText,
      date: normalized.date,
      level: normalized.level,
      routePrefix: Bulletin.getRoutePrefix(data.title),
      terminalId: normalized.terminalId,
      title: normalized.title,
      ...(normalized.url && { url: normalized.url }),
    };
  };

  // remove provider labels without stripping semantic compounds
  static normalizeTitle = (title: string): string => {
    const route = sourceRouteMatch(title);
    return route
      ? title.slice(route[0].length).replace(SOURCE_LABEL_MATCH, "")
      : title;
  };

  static generateIndex = (data: BulletinInput): string =>
    `${data.terminalId}-${data.date}-${data.title}`;

  serialize(): BulletinClass {
    return CacheableModel.serialize({
      bodyHTML: this.bodyHTML,
      bodyText: this.bodyText,
      date: this.date,
      level: this.level,
      routePrefix: this.routePrefix,
      terminalId: this.terminalId,
      title: this.title,
      ...(this.url && { url: this.url }),
    });
  }
}
