import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import i18n from "i18next";
import { Play, Settings } from "lucide-react";
import { DropdownMenu, Dialog, Slider, Tooltip } from "radix-ui";
import { useState } from "react";
import { createRoot } from "react-dom/client";
import { initReactI18next, useTranslation } from "react-i18next";
import { BrowserRouter, Link, Route, Routes, useLocation, useSearchParams } from "react-router";
import "./fonts.css";
import s from "./App.module.css";

void i18n.use(initReactI18next).init({
  lng: "en",
  resources: { en: { translation: { play: "Play", episodes_one: "{{count}} episode", episodes_other: "{{count}} episodes" } } },
  interpolation: { escapeValue: false },
});

const qc = new QueryClient();

function Data() {
  const q = useQuery({ queryKey: ["data"], queryFn: () => fetch("/data.json").then((r) => r.json()) });
  return <span id="query">{q.data ? q.data.ok : "loading"}</span>;
}

function Home() {
  const { t } = useTranslation();
  const [params, setParams] = useSearchParams();
  const [open, setOpen] = useState(false);
  const [vol, setVol] = useState([40]);
  return (
    <div className={s.page}>
      <h1 className={s.title} id="i18n">{t("play")} · {t("episodes", { count: 2 })}</h1>
      <Data />
      <span id="sort">{params.get("sort") ?? "none"}</span>
      <button id="setsort" className={s.btn} onClick={() => setParams({ sort: "year" })}><Play size={20} strokeWidth={1.75} /> sort</button>
      <Link id="link" to="/about">about</Link>
      <Tooltip.Provider delayDuration={500}>
        <Tooltip.Root>
          <Tooltip.Trigger className={s.btn} id="tt" aria-label="Settings"><Settings size={20} strokeWidth={1.75} /></Tooltip.Trigger>
          <Tooltip.Portal><Tooltip.Content className={s.float}>Settings</Tooltip.Content></Tooltip.Portal>
        </Tooltip.Root>
      </Tooltip.Provider>
      <DropdownMenu.Root>
        <DropdownMenu.Trigger className={s.btn} id="menu">Menu</DropdownMenu.Trigger>
        <DropdownMenu.Portal>
          <DropdownMenu.Content className={s.float} id="menu-content">
            <DropdownMenu.Item className={s.item} onSelect={() => setOpen(true)}>Open dialog</DropdownMenu.Item>
            <DropdownMenu.Item className={s.item}>Second</DropdownMenu.Item>
          </DropdownMenu.Content>
        </DropdownMenu.Portal>
      </DropdownMenu.Root>
      <Dialog.Root open={open} onOpenChange={setOpen}>
        <Dialog.Portal>
          <Dialog.Overlay className={s.scrim} />
          <Dialog.Content className={s.dialog} id="dialog">
            <Dialog.Title>Delete library</Dialog.Title>
            <Dialog.Description>Files on disk won't be touched.</Dialog.Description>
            <Dialog.Close className={s.btn}>Close</Dialog.Close>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
      <Slider.Root className={s.slider} value={vol} onValueChange={setVol} max={100} aria-label="Volume">
        <Slider.Track className={s.track}><Slider.Range className={s.range} /></Slider.Track>
        <Slider.Thumb className={s.thumb} id="thumb" aria-label="Volume" />
      </Slider.Root>
      <span id="vol">{vol[0]}</span>
    </div>
  );
}

function About() {
  return <p id="about">about page {useLocation().pathname}</p>;
}

createRoot(document.getElementById("root")!).render(
  <QueryClientProvider client={qc}>
    <BrowserRouter>
      <Routes>
        <Route path="/" element={<Home />} />
        <Route path="/about" element={<About />} />
      </Routes>
    </BrowserRouter>
  </QueryClientProvider>,
);
