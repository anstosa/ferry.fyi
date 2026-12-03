type RouteGroups = Readonly<Record<string, { terminalIds: readonly string[] }>>;
type TerminalCatalog = Readonly<Record<string, { slug: string }>>;
type SlugResolver = (id: string) => string | null | undefined;
type PathResolver = (departureId: string, mateId: string) => string | null;

// require every source identity before either corpus can exercise it
export const requireCanonicalRouteCorpus = (
  groups: RouteGroups,
  terminals: TerminalCatalog,
  resolveSlug: SlugResolver,
  resolvePath: PathResolver
) => {
  const directions = new Map<
    string,
    { departureId: string; mateId: string; terminalSlug: string; path: string }
  >();
  const pathOwners = new Map<string, string>();
  // validate each source group independently of the resolver's output
  for (const { terminalIds } of Object.values(groups)) {
    const slugs = new Map<string, string>();
    // an unknown terminal must not silently shrink the expected corpus
    for (const id of terminalIds) {
      const terminal = terminals[id];
      const slug = resolveSlug(id);
      // both the source catalog and canonical slug must agree
      if (!terminal || !slug || terminal.slug !== slug) {
        throw new Error(`unrepresentable route terminal: ${id}`);
      }
      slugs.set(id, slug);
    }
    // every non-self pair is a required directional document
    for (const departureId of terminalIds) {
      // do not allow the path resolver to filter the source relationships
      for (const mateId of terminalIds) {
        // self-pairs never represent a direction
        if (departureId === mateId) continue;
        const path = resolvePath(departureId, mateId);
        // missing canonicals are gate failures, not exclusions
        if (!path) {
          throw new Error(
            `unrepresentable route direction: ${departureId} to ${mateId}`
          );
        }
        const identity = `${departureId}:${mateId}`;
        const previous = pathOwners.get(path);
        // preserve deduplication only for the same source direction
        if (previous && previous !== identity) {
          throw new Error(`duplicate canonical direction: ${path}`);
        }
        pathOwners.set(path, identity);
        directions.set(identity, {
          departureId,
          mateId,
          terminalSlug: slugs.get(departureId)!,
          path,
        });
      }
    }
  }
  return [...directions.values()];
};
