import React from 'react';
import ReactDOM from 'react-dom/client';
import './styles/index.css';
import { TrayPopover } from './features/tray-popover/TrayPopover';

ReactDOM.createRoot(document.getElementById('tray-root')!).render(
  <React.StrictMode>
    <TrayPopover />
  </React.StrictMode>,
);
