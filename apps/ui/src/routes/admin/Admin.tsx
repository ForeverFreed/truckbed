import { Link, Redirect, Route, Switch, useRoute } from "wouter";
import type { ReactNode } from "react";
import "../../styles/admin.css";
import { AdminLibraries } from "./AdminLibraries";
import { AdminSettings } from "./AdminSettings";
import { AdminUsers } from "./AdminUsers";

function Tab({ href, children }: { href: string; children: ReactNode }) {
  const [active] = useRoute(href);
  return (
    <Link href={href} className={active ? "tab active" : "tab"} aria-current={active ? "page" : undefined}>
      {children}
    </Link>
  );
}

/** Admin area, mounted under /admin (nested router: paths here are relative). */
export default function Admin() {
  return (
    <div className="page admin">
      <div className="page-head">
        <h1>Administration</h1>
        <nav className="season-tabs" aria-label="Admin sections">
          <Tab href="/libraries">Libraries</Tab>
          <Tab href="/users">Users</Tab>
          <Tab href="/settings">Settings</Tab>
        </nav>
      </div>
      <Switch>
        <Route path="/libraries" component={AdminLibraries} />
        <Route path="/users" component={AdminUsers} />
        <Route path="/settings" component={AdminSettings} />
        <Route>
          <Redirect to="/libraries" replace />
        </Route>
      </Switch>
    </div>
  );
}