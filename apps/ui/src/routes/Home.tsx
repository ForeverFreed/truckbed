import type { ItemSummary, Library } from "@nitrate/api-client";
import type { ReactNode } from "react";
import { Link } from "wouter";
import { LandscapeCard, PosterCard } from "../components/Cards";
import { EmptyState, ErrorState, Loading } from "../components/States";
import { api, call, useApi } from "../lib/api";
import { useSession } from "../lib/session";

export function Home() {
  const { user, libraries } = useSession();
  const resume = useApi((signal) => call(api.GET("/api/v1/items/resume", { params: { query: { limit: 20 } }, signal })), []);

  if (libraries.length === 0) {
    return (
      <div className="page">
        <EmptyState title="No libraries yet">
          {user.role === "admin" ? (
            <>
              <p className="muted">Add a folder of movies or TV shows to start building your collection.</p>
              <Link href="/admin/libraries?add=1" className="btn btn-primary">
                Add a library
              </Link>
            </>
          ) : (
            <p className="muted">Ask the server owner to share a library with you.</p>
          )}
        </EmptyState>
      </div>
    );
  }

  return (
    <div className="page page-home">
      {resume.data && resume.data.length > 0 && (
        <Row title="Continue watching">
          {resume.data.map((item) => (
            <li key={item.id} className="row-item row-item-wide">
              <LandscapeCard item={item} />
            </li>
          ))}
        </Row>
      )}
      {libraries.map((lib) => (
        <LatestRow key={lib.id} library={lib} />
      ))}
    </div>
  );
}

function LatestRow({ library }: { library: Library }) {
  const latest = useApi(
    (signal) =>
      call(api.GET("/api/v1/items/latest", { params: { query: { libraryId: library.id, limit: 24 } }, signal })),
    [library.id],
  );
  const title = `Recently added in ${library.name}`;
  const more = (
    <Link href={`/library/${library.id}`} className="row-more">
      See all
    </Link>
  );

  if (latest.error)
    return (
      <Row title={title} action={more}>
        <li className="row-message">
          <ErrorState message={latest.error} onRetry={latest.reload} />
        </li>
      </Row>
    );
  if (!latest.data)
    return (
      <Row title={title} action={more}>
        <li className="row-message">
          <Loading />
        </li>
      </Row>
    );
  if (latest.data.length === 0)
    return (
      <Row title={library.name} action={more}>
        <li className="row-message muted">Nothing here yet. If a scan is running, items will appear soon.</li>
      </Row>
    );
  return (
    <Row title={title} action={more}>
      {latest.data.map((item: ItemSummary) => (
        <li key={item.id} className="row-item">
          <PosterCard item={item} />
        </li>
      ))}
    </Row>
  );
}

function Row({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="row" aria-label={title}>
      <div className="row-head">
        <h2>{title}</h2>
        {action}
      </div>
      <ul className="row-list">{children}</ul>
    </section>
  );
}
