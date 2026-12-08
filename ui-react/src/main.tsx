import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App';
import './styles/tokens.css';
import './styles/app.css';

/* 桌面应用不该弹出 WebView2 的网页右键菜单（刷新 / 另存为 / 检查 / 翻译…）。
   这里整体屏蔽；输入框内的选择、快捷键（Ctrl+C/V/X/A）不受影响。 */
window.addEventListener('contextmenu', (e) => e.preventDefault());

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
