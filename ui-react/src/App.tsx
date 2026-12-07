import { ConnCard, ConfigPage, RecvCard, SendCard } from './components/LeftColumn';
import { LogPanel } from './components/LogPanel';
import { RightPanel } from './components/RightPanel';
import { Sidebar } from './components/Sidebar';
import { TitleBar } from './components/TitleBar';
import { StoreProvider, useStore } from './store';

function Shell() {
  const { page, settings, toastMsg, ready } = useStore();

  return (
    <div className="app">
      <TitleBar />
      <div
        className="layout"
        data-side={settings.sideCollapsed ? 'collapsed' : 'expanded'}
        data-right={settings.rightCollapsed ? 'collapsed' : 'expanded'}
      >
        <Sidebar />
        <div className="col">
          {page === 'config' ? (
            <div className="page">
              <ConfigPage />
            </div>
          ) : (
            <div className="page">
              <ConnCard />
              <RecvCard />
              <SendCard />
            </div>
          )}
        </div>
        <LogPanel />
        <RightPanel />
      </div>
      {!ready && <div className="toast">正在加载配置…</div>}
      {toastMsg && <div className="toast">{toastMsg}</div>}
    </div>
  );
}

export default function App() {
  return (
    <StoreProvider>
      <Shell />
    </StoreProvider>
  );
}
