import {
  Activity,
  Gauge,
  LayoutDashboard,
  ShieldCheck,
  Users,
  type LucideIcon,
} from 'lucide-react';
import type { NavSection } from '@/stores/appStore';

export interface NavItemMeta {
  id: NavSection;
  title: string;
  subtitle: string;
  group: 'overview' | 'tools';
  shortcut: string;
  digit: string;
  icon: LucideIcon;
  /** Gradient for the System-Settings-style icon tile */
  tile: string;
  /** Solid tint used for glows / spotlight */
  tint: string;
}

export const NAV_ITEMS: readonly NavItemMeta[] = [
  {
    id: 'dashboard',
    title: '仪表盘',
    subtitle: '实时总览',
    group: 'overview',
    shortcut: '⌘1',
    digit: '1',
    icon: LayoutDashboard,
    tile: 'linear-gradient(145deg, #6E8BFF 0%, #8B5CF6 100%)',
    tint: '#7C6BFF',
  },
  {
    id: 'accounts',
    title: '账号总览',
    subtitle: '托管与切换',
    group: 'overview',
    shortcut: '⌘2',
    digit: '2',
    icon: Users,
    tile: 'linear-gradient(145deg, #3FA2FF 0%, #0A6CFF 100%)',
    tint: '#1E87FF',
  },
  {
    id: 'tokenUsage',
    title: 'Token 用量',
    subtitle: '消耗与续航',
    group: 'overview',
    shortcut: '⌘3',
    digit: '3',
    icon: Activity,
    tile: 'linear-gradient(145deg, #FFB340 0%, #FF6A3D 100%)',
    tint: '#FF8A3D',
  },
  {
    id: 'speedTest',
    title: '模型测速',
    subtitle: '链路诊断',
    group: 'tools',
    shortcut: '⌘4',
    digit: '4',
    icon: Gauge,
    tile: 'linear-gradient(145deg, #4ADE80 0%, #10B981 100%)',
    tint: '#22C55E',
  },
  {
    id: 'mfaVault',
    title: '2FA 保险库',
    subtitle: '动态验证码',
    group: 'tools',
    shortcut: '⌘5',
    digit: '5',
    icon: ShieldCheck,
    tile: 'linear-gradient(145deg, #A78BFA 0%, #6D28D9 100%)',
    tint: '#8B5CF6',
  },
];

export const NAV_BY_ID: Record<NavSection, NavItemMeta> = Object.fromEntries(
  NAV_ITEMS.map((n) => [n.id, n]),
) as Record<NavSection, NavItemMeta>;

export const SECTION_BY_DIGIT: Record<string, NavSection> = Object.fromEntries(
  NAV_ITEMS.map((n) => [n.digit, n.id]),
);

export const NAV_GROUP_LABEL: Record<NavItemMeta['group'], string> = {
  overview: '概览',
  tools: '工具',
};
