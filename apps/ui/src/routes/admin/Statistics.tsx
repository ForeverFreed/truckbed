import { ChevronLeft } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useParams } from "react-router";
import { useMostPlayed, useUserTotals, type Period, type RankedTitle, type UserTotals } from "@/api/history";
import { useUsers } from "@/api/queries";
import { DataTable, type Column } from "@/components/DataTable";
import { Icon } from "@/components/Icon";
import { Page, Section } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { EmptyState, ErrorState, NotFound } from "@/components/States";
import { cx } from "@/lib/cx";
import { formatDate, formatNumber } from "@/lib/format";
import { usePermissions } from "@/lib/session";
import { useMediaQuery } from "@/lib/useMediaQuery";
import { HistorySection, PeriodPicker, playedText, StatisticsPanel, usePeriod } from "@/routes/settings/HistoryParts";
import h from "@/routes/settings/History.module.css";
import st from "@/routes/settings/Settings.module.css";
import shared from "@/styles/shared.module.css";
import "@/i18n/account";
import "@/i18n/admin";

/**
 * Server → Statistics (DESIGN.md §11), for `manage_users`: the most played movies and series
 * and every user's totals for a period; `/admin/statistics/<user id>` is one user's statistics
 * and history, with Remove and Clear history.
 */
export default function StatisticsPage() {
  const { sub } = useParams();
  const id = Number(sub);
  if (sub === undefined) return <Overview />;
  return <UserPage key={sub} id={Number.isInteger(id) && id > 0 ? id : null} />;
}

function Overview() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const [period, setPeriod] = usePeriod();
  const totals = useUserTotals(period);
  const [visible, setVisible] = useState(["user", "plays", "time", "last"]);
  const users = totals.data?.users ?? [];
  const columns: Column<UserTotals>[] = [
    {
      id: "user",
      label: t("statistics.colUser"),
      width: 220,
      required: true,
      render: (u) => (
        <span className={h.truncate} title={u.displayName}>
          {u.displayName}
        </span>
      ),
    },
    { id: "plays", label: t("statistics.colPlays"), width: 100, align: "end", render: (u) => formatNumber(u.plays) },
    { id: "time", label: t("statistics.colTime"), width: 140, align: "end", render: (u) => playedText(u.playedMs) },
    {
      id: "last",
      label: t("statistics.colLast"),
      width: 170,
      render: (u) => (u.lastPlayedAt ? formatDate(u.lastPlayedAt) : <span className={shared.muted}>{t("statistics.never")}</span>),
    },
  ];
  return (
    <Page title={t("server.statistics")} actions={<PeriodPicker period={period} onChange={setPeriod} />}>
      <MostPlayed period={period} />
      <Section title={t("statistics.users")} id="setting-user-statistics">
        {totals.error && !totals.data ? (
          <ErrorState error={totals.error} onRetry={() => void totals.refetch()} />
        ) : !totals.data ? (
          <Delayed>
            <SkeletonText lines={4} />
          </Delayed>
        ) : users.length === 0 ? (
          <EmptyState title={t("statistics.noUsers")} />
        ) : (
          <DataTable
            label={t("statistics.users")}
            columns={columns}
            visible={visible}
            onVisibleChange={setVisible}
            count={users.length}
            rowAt={(i) => users[i]}
            rowKey={(u) => u.userId}
            onRowOpen={(u) => void navigate(`/admin/statistics/${u.userId}${period ? `?days=${period}` : ""}`)}
            storageKey="statistics-users"
          />
        )}
      </Section>
    </Page>
  );
}

function MostPlayed({ period }: { period: Period }) {
  const { t } = useTranslation();
  const most = useMostPlayed(period);
  return (
    <Section title={t("statistics.mostPlayed")} id="setting-most-played">
      {most.error && !most.data ? (
        <ErrorState error={most.error} onRetry={() => void most.refetch()} />
      ) : !most.data ? (
        <Delayed>
          <SkeletonText lines={6} />
        </Delayed>
      ) : (
        <div className={h.breakdowns}>
          <Ranked title={t("statistics.movies")} titles={most.data.movies} empty={t("statistics.noMovies")} />
          <Ranked title={t("statistics.series")} titles={most.data.series} empty={t("statistics.noSeries")} help={t("statistics.seriesHelp")} />
        </div>
      )}
    </Section>
  );
}

function Ranked({ title, titles, empty, help }: { title: string; titles: RankedTitle[]; empty: string; help?: string }) {
  const { t } = useTranslation();
  const max = Math.max(1, ...titles.map((r) => r.plays));
  return (
    <div className={h.breakdown}>
      <h3 className={h.breakdownTitle}>{title}</h3>
      {help && titles.length > 0 && <p className={shared.mutedSmall}>{help}</p>}
      {titles.length === 0 ? (
        <p className={shared.mutedSmall}>{empty}</p>
      ) : (
        <ol className={h.ranked} aria-label={title}>
          {titles.map((r, i) => (
            <li key={`${r.itemId ?? "gone"}-${r.title}-${i}`} className={h.rankRow}>
              <span className={h.rankTitle} title={r.title}>
                {r.itemId ? (
                  <Link to={`/item/${r.itemId}`} className={h.rankLink}>
                    {r.title}
                  </Link>
                ) : (
                  r.title
                )}
              </span>
              <span className={h.barTrack} aria-hidden="true">
                <span className={h.barFill} style={{ inlineSize: `${(r.plays / max) * 100}%` }} />
              </span>
              <span className={h.barValue}>{t("statistics.playsCount", { count: r.plays })}</span>
            </li>
          ))}
        </ol>
      )}
    </div>
  );
}

/** One user's statistics and history. */
function UserPage({ id }: { id: number | null }) {
  const { t } = useTranslation();
  const [period, setPeriod] = usePeriod();
  // The name comes with every user's totals (all time: it doesn't depend on the period).
  const totals = useUserTotals(null);
  const user = totals.data?.users.find((u) => u.userId === id);
  // An account whose role can do more than the viewer's own: its history is theirs to read,
  // not to clear (the server refuses).
  const can = usePermissions();
  const account = useUsers().data?.find((u) => u.id === id);
  const locked = account && !account.permissions.every(can) ? t("admin.users.beyondYou") : undefined;
  // Phones have the same link in the top bar (the settings area sets it).
  const phone = !useMediaQuery("(min-width: 900px)");
  const back = phone ? null : (
    <Link to={`/admin/statistics${period ? `?days=${period}` : ""}`} className={cx(st.backLink, st.subpageBack)}>
      <Icon icon={ChevronLeft} size="sm" className={st.backIcon} />
      {t("statistics.backToList")}
    </Link>
  );
  if (id === null || (totals.data && !user))
    return (
      <>
        {back}
        <NotFound title={t("statistics.userNotFoundTitle")} body={t("statistics.userNotFoundBody")} />
      </>
    );
  if (totals.error && !totals.data)
    return (
      <>
        {back}
        <ErrorState error={totals.error} onRetry={() => void totals.refetch()} page />
      </>
    );
  if (!user)
    return (
      <>
        {back}
        <Delayed>
          <div className={st.subpageLoading}>
            <SkeletonText lines={6} />
          </div>
        </Delayed>
      </>
    );
  return (
    <>
      {back}
      <Page title={user.displayName}>
        <Section title={t("watchHistory.statistics")} id="user-statistics" actions={<PeriodPicker period={period} onChange={setPeriod} />}>
          <StatisticsPanel whose={user.userId} period={period} />
        </Section>
        <HistorySection whose={user.userId} name={user.displayName} id="user-history" locked={locked} />
      </Page>
    </>
  );
}
