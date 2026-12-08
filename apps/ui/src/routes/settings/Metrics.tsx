import { useSearchParams } from "react-router";
import { useTranslation } from "react-i18next";
import { RANGES, useMetrics, type MetricPoint, type MetricsRange, type MetricsReport } from "@/api/metrics";
import { Graph, type GraphPoint } from "@/components/Graph";
import { Notice } from "@/components/Notice";
import { Select } from "@/components/Select";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { formatBytes, formatPercent, formatRate, formatTime } from "@/lib/format";
import shared from "@/styles/shared.module.css";
import { ServerPage } from "./ServerPage";
import { SettingsForm } from "./SettingsForm";
import s from "./Metrics.module.css";
import "@/i18n/admin";

const isRange = (v: string | null): v is MetricsRange => RANGES.some((r) => r === v);

/** The range in the URL (`?range=`), the last hour by default. */
function useRange(): [MetricsRange, (r: MetricsRange) => void] {
  const [params, setParams] = useSearchParams();
  const raw = params.get("range");
  const range = isRange(raw) ? raw : "hour";
  const set = (r: MetricsRange) =>
    setParams(
      (prev) => {
        const next = new URLSearchParams(prev);
        if (r === "hour") next.delete("range");
        else next.set("range", r);
        return next;
      },
      { replace: true },
    );
  return [range, set];
}

/**
 * Server → Metrics (DESIGN.md §11), for `manage_settings`: the server's processor, memory,
 * graphics card and network use over the last hour, day, week or 30 days, one graph each,
 * fetched again whenever the server takes a sample; then the `[metrics]` settings.
 */
export default function MetricsPage() {
  const { t } = useTranslation();
  const [range, setRange] = useRange();
  const report = useMetrics(range);
  const label = { hour: t("metrics.hour"), day: t("metrics.day"), week: t("metrics.week"), month: t("metrics.month") } satisfies Record<MetricsRange, string>;
  return (
    <ServerPage
      title={t("server.metrics")}
      actions={<Select aria-label={t("metrics.range")} value={range} onValueChange={(v) => isRange(v) && setRange(v)} options={RANGES.map((r) => ({ value: r, label: label[r] }))} />}
    >
      {report.error && !report.data ? (
        <ErrorState error={report.error} onRetry={() => void report.refetch()} />
      ) : !report.data ? (
        <Delayed>
          <SkeletonText lines={6} />
        </Delayed>
      ) : (
        <Graphs report={report.data} />
      )}
      <SettingsForm category="metrics" page="metrics" />
    </ServerPage>
  );
}

function Graphs({ report }: { report: MetricsReport }) {
  const { t } = useTranslation();
  const { sources, points, range } = report;
  const over = { hour: t("metrics.overHour"), day: t("metrics.overDay"), week: t("metrics.overWeek"), month: t("metrics.overMonth") }[range];
  const ago = { hour: t("metrics.agoHour"), day: t("metrics.agoDay"), week: t("metrics.agoWeek"), month: t("metrics.agoMonth") }[range];
  const series = (pick: (p: MetricPoint) => number | null | undefined): GraphPoint[] => points.map((p) => ({ at: p.at, value: pick(p) ?? null }));
  const highest = (pick: (p: MetricPoint) => number | null | undefined) => Math.max(0, ...points.map((p) => pick(p) ?? 0));
  const common = {
    from: report.from,
    to: report.to,
    // A missing sample or two isn't a gap; more is.
    gapMs: report.stepSeconds * 1000 * 2.5,
    formatTime: (at: number) => formatTime(at, range !== "hour" && range !== "day"),
    range: over,
    startLabel: ago,
    endLabel: t("metrics.now"),
  };
  // A bandwidth scale with room above the peak, never below 1 Mbps.
  const rateMax = (pick: (p: MetricPoint) => number | null | undefined) => Math.max(125_000, highest(pick) * 1.1);
  const memoryTotal = highest((p) => p.memoryTotal);
  const gpuTotal = highest((p) => p.gpuMemoryTotal);
  const gpu = sources.gpu;

  return (
    <>
      {!report.enabled && <Notice tone="info">{t("metrics.off")}</Notice>}
      {points.length === 0 && <EmptyState title={t("metrics.emptyTitle")}>{report.enabled ? t("metrics.emptyBody", { count: report.sampleSeconds }) : t("metrics.emptyOff")}</EmptyState>}
      {points.length > 0 && (
        <div className={s.graphs}>
          {sources.cpu && <Graph {...common} title={t("metrics.cpu")} note={t("metrics.cpuNote")} points={series((p) => p.cpu)} max={100} format={formatPercent} />}
          {sources.memory && (
            <Graph
              {...common}
              title={t("metrics.memory")}
              note={t(sources.memoryLimit ? "metrics.memoryLimit" : "metrics.memoryTotal", { total: formatBytes(memoryTotal) })}
              points={series((p) => p.memoryUsed)}
              max={memoryTotal}
              format={formatBytes}
            />
          )}
          {gpu && <Graph {...common} title={gpu.name ? t("metrics.gpuNamed", { name: gpu.name }) : t("metrics.gpu")} note={t("metrics.gpuNote")} points={series((p) => p.gpuBusy)} max={100} format={formatPercent} />}
          {gpu?.memory && (
            <Graph
              {...common}
              title={t("metrics.gpuMemory")}
              note={t("metrics.gpuMemoryTotal", { total: formatBytes(gpuTotal) })}
              points={series((p) => p.gpuMemoryUsed)}
              max={gpuTotal}
              format={formatBytes}
            />
          )}
          <Graph {...common} title={t("metrics.sent")} note={t("metrics.sentNote")} points={series((p) => p.sent)} max={rateMax((p) => p.sent)} format={formatRate} />
          <Graph {...common} title={t("metrics.received")} note={t("metrics.receivedNote")} points={series((p) => p.received)} max={rateMax((p) => p.received)} format={formatRate} />
        </div>
      )}
      {!gpu && sources.gpuUnavailable && <p className={shared.mutedSmall}>{t(`metrics.noGpu.${sources.gpuUnavailable}`)}</p>}
      {!sources.cpu && !sources.memory && <p className={shared.mutedSmall}>{t("metrics.notLinux")}</p>}
    </>
  );
}
