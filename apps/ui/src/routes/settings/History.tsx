import { useTranslation } from "react-i18next";
import { Page, Section } from "@/components/Page";
import { HistorySection, PeriodPicker, StatisticsPanel, usePeriod } from "./HistoryParts";
import "@/i18n/account";

/**
 * My settings → History (DESIGN.md §11): your statistics for a period, then your watch
 * history with Remove and Clear history.
 */
export default function HistoryPage() {
  const { t } = useTranslation();
  const [period, setPeriod] = usePeriod();
  return (
    <Page title={t("me.history")}>
      <Section title={t("history.statisticsTitle")} id="setting-history-statistics" actions={<PeriodPicker period={period} onChange={setPeriod} />}>
        <StatisticsPanel whose="me" period={period} />
      </Section>
      <HistorySection whose="me" id="setting-history-list" />
    </Page>
  );
}
