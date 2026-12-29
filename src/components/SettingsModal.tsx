import React, { useState, useEffect, useRef } from 'react';
import {
  X,
  Terminal as TermIcon,
  Save,
  Check,
  RefreshCw,
  AlertCircle,
  CheckCircle2,
  HardDrive,
  Type,
  Image as ImageIcon,
  FolderOpen,
  Globe,
  AlertTriangle,
  GitBranch,
  ShieldCheck,
  ShieldAlert,
  Key,
  ArrowRight,
  Zap,
  FileCode,
  Info,
  ExternalLink,
  Heart,
  Scale,
} from 'lucide-react';
import {
  AppConfig,
  AiAuthStatus,
  AiBackendKind,
  AiBackendStatusPayload,
  Language,
} from '../types';
import { THEMES } from '../theme';
import { TauriApi, type BuildInfo } from '../services/tauriApi';
import { formatBuildInfoFull, formatBuildInfoShort } from '../services/buildInfo';
import { aiConnectionStore } from '../services/aiConnectionStatus';
import {
  migrateLocalhostEndpointLocally,
  validateLocalAiEndpoint,
} from '../services/aiEndpointValidation';
import {
  applyFetchedModelSelection,
  DEFAULT_OPENAI_COMPAT_ENDPOINT,
  executeAiStatusCheck,
  getEndpointForBackend,
  getModelForBackend,
  normalizeEndpointForMatch,
  resolveEffectiveAiStatus,
  resolveEffectiveAuthStatus,
  resolveEffectiveModelList,
  withBackendEndpoint,
  withBackendModel,
  withProviderSwitched,
} from '../services/aiSettingsState';
import { useI18n, translations } from '../i18n';
import { getCurrentWebview } from '@tauri-apps/api/webview';

const ACKNOWLEDGED_PROJECTS = [
  {
    name: 'Tauri',
    descKey: 'projectTauriDesc' as const,
    url: 'https://tauri.app/',
    license: 'Apache-2.0 / MIT',
  },
  {
    name: 'React',
    descKey: 'projectReactDesc' as const,
    url: 'https://react.dev/',
    license: 'MIT',
  },
  {
    name: 'Rust',
    descKey: 'projectRustDesc' as const,
    url: 'https://www.rust-lang.org/',
    license: 'MIT / Apache-2.0',
  },
  {
    name: 'Vite',
    descKey: 'projectViteDesc' as const,
    url: 'https://vite.dev/',
    license: 'MIT',
  },
  {
    name: 'xterm.js',
    descKey: 'projectXtermDesc' as const,
    url: 'https://xtermjs.org/',
    license: 'MIT',
  },
  {
    name: 'Prism.js',
    descKey: 'projectPrismDesc' as const,
    url: 'https://prismjs.com/',
    license: 'MIT',
  },
  {
    name: 'Lucide Icons',
    descKey: 'projectLucideDesc' as const,
    url: 'https://lucide.dev/',
    license: 'MIT',
  },
] as const;

interface SettingsModalProps {
  isOpen: boolean;
  onClose: () => void;
  config: AppConfig;
  onSaveConfig: (newConfig: AppConfig) => void;
  initialAiStatus?: AiBackendStatusPayload | null;
  initialAuthStatus?: AiAuthStatus | null;
  initialBuildInfo?: BuildInfo | null;
}

const inputStyle: React.CSSProperties = {
  backgroundColor: '#181e2e',
  color: '#f8fafc',
  border: '1px solid rgba(56, 189, 248, 0.25)',
  borderRadius: '6px',
  padding: '8px 12px',
  fontSize: '13px',
  outline: 'none',
  width: '100%',
  colorScheme: 'dark',
};

const getFontOptions = (lang: string) => [
  {
    label: lang === 'ja' ? 'JetBrainsMono Nerd Font (推奨)' : 'JetBrainsMono Nerd Font (Recommended)',
    value: "'JetBrainsMono Nerd Font', 'JetBrains Mono', 'Symbols Nerd Font Mono', monospace",
  },
  {
    label: 'MesloLGS NF (Powerlevel10k / Oh My Posh)',
    value: "'MesloLGS NF', 'MesloLGS Nerd Font', 'Symbols Nerd Font Mono', monospace",
  },
  {
    label: lang === 'ja' ? 'FiraCode Nerd Font (リガチャ対応)' : 'FiraCode Nerd Font (Ligatures)',
    value: "'FiraCode Nerd Font', 'Fira Code', 'Symbols Nerd Font Mono', monospace",
  },
  {
    label: 'Hack Nerd Font',
    value: "'Hack Nerd Font', 'Hack', 'Symbols Nerd Font Mono', monospace",
  },
  {
    label: 'CaskaydiaCove Nerd Font (Cascadia Code)',
    value: "'CaskaydiaCove Nerd Font', 'Cascadia Code', 'Symbols Nerd Font Mono', monospace",
  },
  {
    label: 'SauceCodePro Nerd Font (Source Code Pro)',
    value: "'SauceCodePro Nerd Font', 'Source Code Pro', 'Symbols Nerd Font Mono', monospace",
  },
  {
    label: lang === 'ja' ? 'Symbols Nerd Font Only (記号フォールバック)' : 'Symbols Nerd Font Only (Symbol Fallback)',
    value: "'Symbols Nerd Font Mono', 'JetBrains Mono', monospace",
  },
  {
    label: lang === 'ja' ? 'システム等幅 (monospace)' : 'System Monospace (monospace)',
    value: 'monospace',
  },
  {
    label: lang === 'ja' ? 'カスタムフォント...' : 'Custom Font...',
    value: 'custom',
  },
];

export const SettingsModal: React.FC<SettingsModalProps> = ({
  isOpen,
  onClose,
  config,
  onSaveConfig,
  initialAiStatus = null,
  initialAuthStatus = null,
  initialBuildInfo = null,
}) => {
  const { t: globalT } = useI18n();
  const [formData, setFormData] = useState<AppConfig>({ ...config });
  const selectedLang = formData.general?.language || 'en-US';
  const t = translations[selectedLang] || globalT;
  const [aiStatus, setAiStatus] = useState<AiBackendStatusPayload | null>(initialAiStatus);
  const [isCheckingBackend, setIsCheckingBackend] = useState(false);
  const [authStatus, setAuthStatus] = useState<AiAuthStatus | null>(initialAuthStatus);
  const [buildInfo, setBuildInfo] = useState<BuildInfo | null>(initialBuildInfo);
  const [bearerTokenInput, setBearerTokenInput] = useState('');
  const [isSavingAuth, setIsSavingAuth] = useState(false);
  const [authFeedback, setAuthFeedback] = useState<string | null>(null);
  const [aiSaveError, setAiSaveError] = useState<string | null>(null);
  const [savedSuccess, setSavedSuccess] = useState(false);
  const [bgMode, setBgMode] = useState<'none' | 'preset_cyberpunk' | 'custom'>('none');
  const [customBgPath, setCustomBgPath] = useState<string>('');
  const [wallpaperError, setWallpaperError] = useState<string | null>(null);
  const [isDraggingOver, setIsDraggingOver] = useState<boolean>(false);
  const [isCustomFont, setIsCustomFont] = useState(false);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const prevIsOpenRef = useRef(false);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useEffect(() => {
    let active = true;
    void TauriApi.getBuildInfo().then((info) => {
      if (active) {
        setBuildInfo(info);
      }
    });
    return () => {
      active = false;
    };
  }, []);
  const latestAiConfigRef = useRef(formData.ai);
  latestAiConfigRef.current = formData.ai;
  const checkRequestSeqRef = useRef(0);

  const activeBackend: AiBackendKind =
    formData.ai.provider === 'openai_compatible' ? 'openai_compatible' : 'ollama';

  const fetchBackendStatus = async (backend?: AiBackendKind, endpointOverride?: string) => {
    const targetBackend: AiBackendKind =
      backend ??
      (latestAiConfigRef.current.provider === 'openai_compatible' ? 'openai_compatible' : 'ollama');
    const targetEndpoint =
      endpointOverride ?? getEndpointForBackend(latestAiConfigRef.current, targetBackend);
    const requestId = ++checkRequestSeqRef.current;
    setIsCheckingBackend(true);

    const isStillCurrent = () => {
      if (checkRequestSeqRef.current !== requestId) {
        return false;
      }
      const currentBackend: AiBackendKind =
        latestAiConfigRef.current.provider === 'openai_compatible'
          ? 'openai_compatible'
          : 'ollama';
      if (currentBackend !== targetBackend) {
        return false;
      }
      return (
        normalizeEndpointForMatch(getEndpointForBackend(latestAiConfigRef.current, targetBackend)) ===
        normalizeEndpointForMatch(targetEndpoint)
      );
    };

    await executeAiStatusCheck({
      targetBackend,
      targetEndpoint,
      isStillCurrent,
      client: {
        checkConnection: (b, ep) => TauriApi.aiBackendCheckConnection(b, ep),
        getAuthStatus: (b) => TauriApi.aiBackendGetAuthStatus(b),
      },
      onSuccess: (status, auth) => {
        setAiStatus(status);
        if (auth) {
          setAuthStatus(auth);
        }
        aiConnectionStore.applyBackendStatusPayload(status);
        setFormData((prev) => ({
          ...prev,
          ai: applyFetchedModelSelection(prev.ai, targetBackend, status),
        }));
      },
      onFailure: (failureStatus) => {
        setAiStatus(failureStatus);
        setAuthStatus(failureStatus.auth_status);
        aiConnectionStore.applyBackendStatusPayload(failureStatus);
      },
      onDone: () => {
        if (checkRequestSeqRef.current === requestId) {
          setIsCheckingBackend(false);
        }
      },
    });
  };

  const handleMigrateLocalhost = async () => {
    const currentEndpoint = getEndpointForBackend(formData.ai, activeBackend);
    setAiSaveError(null);
    let migrated: string | null = null;
    try {
      migrated = await TauriApi.aiBackendMigrateLocalhostEndpoint(activeBackend, currentEndpoint);
    } catch {
      migrated = migrateLocalhostEndpointLocally(currentEndpoint);
    }
    if (!migrated) {
      setAiSaveError('Failed to migrate legacy localhost endpoint.');
      return;
    }
    latestAiConfigRef.current = withBackendEndpoint(
      latestAiConfigRef.current,
      activeBackend,
      migrated
    );
    setFormData((prev) => ({
      ...prev,
      ai: withBackendEndpoint(prev.ai, activeBackend, migrated!),
    }));
    await fetchBackendStatus(activeBackend, migrated);
  };

  const handleSaveAuth = async () => {
    const trimmed = bearerTokenInput.trim();
    if (!trimmed) return;
    setIsSavingAuth(true);
    setAuthFeedback(null);
    try {
      const next = await TauriApi.aiBackendSetAuth(activeBackend, trimmed);
      setAuthStatus(next);
      setBearerTokenInput('');
      setAuthFeedback(t.settings.aiAuthConfiguredBadge);
      await fetchBackendStatus(activeBackend);
    } catch (err: any) {
      const msg = typeof err === 'string' ? err : err?.message || String(err);
      setAuthFeedback(msg);
    } finally {
      setIsSavingAuth(false);
    }
  };

  const handleClearAuth = async () => {
    setIsSavingAuth(true);
    setAuthFeedback(null);
    try {
      const next = await TauriApi.aiBackendClearAuth(activeBackend);
      setAuthStatus(next);
      setBearerTokenInput('');
      setAuthFeedback(t.settings.aiAuthNotRequiredBadge);
      await fetchBackendStatus(activeBackend);
    } catch (err: any) {
      const msg = typeof err === 'string' ? err : err?.message || String(err);
      setAuthFeedback(msg);
    } finally {
      setIsSavingAuth(false);
    }
  };

  // Only initialize form data when modal transitions from closed to open
  useEffect(() => {
    if (isOpen && !prevIsOpenRef.current) {
      const initialBackend: AiBackendKind =
        config.ai.provider === 'openai_compatible' ? 'openai_compatible' : 'ollama';
      const initialAi: AppConfig['ai'] = {
        ...config.ai,
        provider: initialBackend,
        openai_compat_endpoint:
          config.ai.openai_compat_endpoint ?? DEFAULT_OPENAI_COMPAT_ENDPOINT,
        openai_compat_model: config.ai.openai_compat_model ?? '',
      };
      latestAiConfigRef.current = initialAi;
      setFormData({
        ...config,
        ai: initialAi,
      });
      setAiStatus(initialAiStatus ?? null);
      setAuthStatus(initialAuthStatus ?? null);
      setWallpaperError(null);
      setAiSaveError(null);
      setAuthFeedback(null);
      setBearerTokenInput('');
      setIsDraggingOver(false);
      fetchBackendStatus(initialBackend, getEndpointForBackend(initialAi, initialBackend));
      const initialLang = config.general?.language || 'en-US';
      const isKnownPreset = getFontOptions(initialLang).some((f) => f.value === config.terminal.font_family);
      setIsCustomFont(!isKnownPreset && config.terminal.font_family !== 'custom');

      // Initialize background image state
      const bg = config.terminal.background_image;
      if (!bg || bg === 'none') {
        setBgMode('none');
        setCustomBgPath('');
      } else if (bg === 'preset_cyberpunk' || bg === 'preset_official') {
        setBgMode('preset_cyberpunk');
        setCustomBgPath('');
      } else {
        setBgMode('custom');
        setCustomBgPath(bg);
      }
    }
    prevIsOpenRef.current = isOpen;
  }, [isOpen, config]);

  // Keydown Escape handler decoupled from form data lifecycle
  useEffect(() => {
    if (!isOpen) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onCloseRef.current();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [isOpen]);

  // Tauri native Window Drag and Drop listener for Linux WebKitGTK
  useEffect(() => {
    if (!isOpen) return;
    let isMounted = true;
    let unlistenFn: (() => void) | null = null;

    try {
      getCurrentWebview().onDragDropEvent(async (event) => {
        if (!isMounted) return;
        const payload = event.payload;
        if (payload.type === 'enter' || payload.type === 'over') {
          setIsDraggingOver(true);
        } else if (payload.type === 'leave') {
          setIsDraggingOver(false);
        } else if (payload.type === 'drop') {
          setIsDraggingOver(false);
          const paths = payload.paths;
          if (paths && paths.length > 0) {
            const rawPath = paths[0];
            try {
              await TauriApi.validateWallpaperPath(rawPath);
              setWallpaperError(null);
              setBgMode('custom');
              setCustomBgPath(rawPath);
              setFormData((prev) => ({
                ...prev,
                terminal: { ...prev.terminal, background_image: rawPath },
              }));
              document.documentElement.style.setProperty(
                '--live-wallpaper-opacity',
                String(formData.terminal.background_opacity ?? 0.85)
              );
            } catch (err: any) {
              console.warn('Dropped wallpaper validation failed:', err);
              const errMsg = typeof err === 'string' ? err : err?.message || String(err);
              setWallpaperError(errMsg);
            }
          }
        }
      }).then((unlisten) => {
        if (isMounted) {
          unlistenFn = unlisten;
        } else {
          unlisten();
        }
      }).catch((e) => {
        console.warn('onDragDropEvent listener failed:', e);
      });
    } catch (e) {
      console.warn('getCurrentWebview not available:', e);
    }

    return () => {
      isMounted = false;
      if (unlistenFn) {
        unlistenFn();
      }
    };
  }, [isOpen, formData.terminal.background_opacity]);

  if (!isOpen) return null;

  const handleBgModeChange = (mode: 'none' | 'preset_cyberpunk' | 'custom') => {
    setBgMode(mode);
    setWallpaperError(null);
    if (mode === 'none') {
      setFormData((prev) => ({
        ...prev,
        terminal: { ...prev.terminal, background_image: undefined },
      }));
    } else if (mode === 'preset_cyberpunk') {
      setFormData((prev) => ({
        ...prev,
        terminal: { ...prev.terminal, background_image: 'preset_cyberpunk' },
      }));
    } else {
      if (customBgPath) {
        setFormData((prev) => ({
          ...prev,
          terminal: { ...prev.terminal, background_image: customBgPath },
        }));
      }
    }
  };

  const handleCustomPathChange = (val: string) => {
    setCustomBgPath(val);
    setWallpaperError(null);
    setFormData((prev) => ({
      ...prev,
      terminal: { ...prev.terminal, background_image: val.trim() ? val : undefined },
    }));
  };

  // Browse for wallpaper image using native file dialog with file-input fallback
  const handleBrowseClick = async () => {
    setWallpaperError(null);
    try {
      const selectedPath = await TauriApi.pickWallpaperFile();
      if (selectedPath) {
        setCustomBgPath(selectedPath);
        setFormData((prev) => ({
          ...prev,
          terminal: { ...prev.terminal, background_image: selectedPath },
        }));
        return;
      }
    } catch (err: any) {
      console.warn('Native picker error:', err);
      const errMsg = typeof err === 'string' ? err : err?.message || String(err);
      if (/^(EINVAL|ENOENT|EACCES|EIO):/.test(errMsg.trim())) {
        setWallpaperError(errMsg);
        return;
      }
    }
    fileInputRef.current?.click();
  };

  // Local File Selector fallback using Tauri backend to save directly to disk
  const handleFileSelect = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    setWallpaperError(null);

    try {
      const buffer = await file.arrayBuffer();
      const bytes = new Uint8Array(buffer);
      const savedPath = await TauriApi.saveWallpaperFile(file.name, bytes);
      setCustomBgPath(savedPath);
      setFormData((prev) => ({
        ...prev,
        terminal: { ...prev.terminal, background_image: savedPath },
      }));
    } catch (err: any) {
      console.error('Failed to save wallpaper file:', err);
      const errMsg = typeof err === 'string' ? err : err?.message || String(err);
      setWallpaperError(errMsg);
    }
  };

  // Drag and drop handler for wallpaper images
  const handleDrop = async (e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    setIsDraggingOver(false);
    setWallpaperError(null);

    // 1. Try extracting local file path from text/uri-list or text/plain (standard Linux desktop file managers)
    const uriList = e.dataTransfer.getData('text/uri-list') || e.dataTransfer.getData('text/plain');
    let localPath = '';
    if (uriList) {
      const firstLine = uriList.split('\n')[0].trim();
      if (firstLine.startsWith('file://')) {
        localPath = decodeURIComponent(firstLine.replace(/^file:\/\//, ''));
      } else if (firstLine.startsWith('/')) {
        localPath = firstLine;
      }
    }

    const file = e.dataTransfer.files?.[0];
    if (!localPath && (file as any)?.path) {
      localPath = (file as any).path;
    }

    if (localPath) {
      try {
        await TauriApi.validateWallpaperPath(localPath);
        setCustomBgPath(localPath);
        setFormData((prev) => ({
          ...prev,
          terminal: { ...prev.terminal, background_image: localPath },
        }));
        return;
      } catch (err: any) {
        console.warn('Direct path drop validation failed, attempting byte read:', err);
      }
    }

    if (file) {
      try {
        const buffer = await file.arrayBuffer();
        if (buffer && buffer.byteLength > 0) {
          const bytes = new Uint8Array(buffer);
          const savedPath = await TauriApi.saveWallpaperFile(file.name, bytes);
          setCustomBgPath(savedPath);
          setFormData((prev) => ({
            ...prev,
            terminal: { ...prev.terminal, background_image: savedPath },
          }));
          return;
        }
      } catch (err: any) {
        console.error('Failed to save dropped wallpaper:', err);
        const errMsg = typeof err === 'string' ? err : err?.message || String(err);
        setWallpaperError(errMsg);
      }
    }
  };

  const handleOpenExternalUrl = (url: string) => {
    TauriApi.openExternalUrl(url).catch((err) => {
      console.warn('Failed to open external url:', err);
      if (typeof window !== 'undefined') {
        window.open(url, '_blank', 'noopener,noreferrer');
      }
    });
  };

  const handleSave = async () => {
    setWallpaperError(null);
    setAiSaveError(null);
    try {
      const ollamaCheck = validateLocalAiEndpoint(formData.ai.ollama_endpoint);
      if (!ollamaCheck.valid) {
        setAiSaveError(ollamaCheck.error || 'Invalid Ollama endpoint.');
        return;
      }
      const openAiEndpoint =
        formData.ai.openai_compat_endpoint ?? 'http://127.0.0.1:1234/v1';
      const openAiCheck = validateLocalAiEndpoint(openAiEndpoint);
      if (!openAiCheck.valid) {
        setAiSaveError(openAiCheck.error || 'Invalid OpenAI-compatible endpoint.');
        return;
      }

      if (formData.terminal.background_image && bgMode === 'custom') {
        await TauriApi.validateWallpaperPath(formData.terminal.background_image);
      }
      const sanitizedConfig: AppConfig = {
        ...formData,
        ai: {
          ...formData.ai,
          provider: activeBackend,
          ollama_endpoint: ollamaCheck.normalized || formData.ai.ollama_endpoint.trim(),
          openai_compat_endpoint: openAiCheck.normalized || openAiEndpoint.trim(),
          openai_compat_model: formData.ai.openai_compat_model ?? '',
        },
        general: {
          ...formData.general,
          language: formData.general?.language || 'en-US',
        },
        terminal: {
          ...formData.terminal,
          font_size: Math.max(10, Math.min(32, formData.terminal.font_size || 14)),
        },
        kitty_graphics: formData.kitty_graphics
          ? {
              ...formData.kitty_graphics,
              max_dimension: Math.max(1024, Math.min(8192, formData.kitty_graphics.max_dimension || 4096)),
              max_payload_mb: Math.max(4, Math.min(64, formData.kitty_graphics.max_payload_mb || 16)),
              cache_limit_mb: Math.max(64, Math.min(1024, formData.kitty_graphics.cache_limit_mb || 256)),
            }
          : undefined,
        editor: {
          autosave: formData.editor?.autosave ?? true,
        },
        history: {
          retention_days: Math.max(7, Math.min(90, Math.round(formData.history?.retention_days ?? 30))),
          max_size_mb: Math.max(5, Math.min(50, Math.round(formData.history?.max_size_mb ?? 50))),
          max_records: Math.max(100, Math.min(10000, Math.round(formData.history?.max_records ?? 10000))),
        },
      };
      await TauriApi.saveConfig(sanitizedConfig);
      onSaveConfig(sanitizedConfig);
      setSavedSuccess(true);
      setTimeout(() => {
        setSavedSuccess(false);
        onCloseRef.current();
      }, 700);
    } catch (err: any) {
      console.error('Failed to save config:', err);
      const errMsg = typeof err === 'string' ? err : err?.message || String(err);
      setAiSaveError(errMsg);
      setWallpaperError(errMsg);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="ai-modal"
        style={{ width: '700px', maxWidth: '92vw', backgroundColor: '#131722', color: '#f8fafc' }}
        onClick={(e) => e.stopPropagation()}
      >
        <div
          className="ai-modal-header"
          style={{
            borderBottom: '1px solid rgba(255, 255, 255, 0.08)',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            padding: '18px 22px',
          }}
        >
          <div
            className="ai-modal-title"
            style={{
              color: 'var(--fg-main)',
              display: 'flex',
              alignItems: 'center',
              gap: '16px',
            }}
          >
            <div
              style={{
                width: '60px',
                height: '60px',
                borderRadius: '14px',
                background: 'linear-gradient(135deg, rgba(255, 255, 255, 0.07), rgba(56, 189, 248, 0.05))',
                border: '1px solid rgba(255, 255, 255, 0.16)',
                boxShadow: '0 4px 20px rgba(0, 0, 0, 0.4), 0 0 20px rgba(56, 189, 248, 0.2)',
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                flexShrink: 0,
              }}
            >
              <img
                src="/waddle-icon.svg"
                alt="Waddle"
                style={{
                  width: '46px',
                  height: '46px',
                  borderRadius: '6px',
                  objectFit: 'contain',
                  filter: 'drop-shadow(0 0 8px var(--accent-glow))',
                }}
              />
            </div>
            <span
              style={{
                fontFamily: 'var(--font-mono, monospace)',
                fontSize: '26px',
                fontWeight: 700,
                letterSpacing: '0.5px',
                color: '#f8fafc',
              }}
            >
              {t.settings.modalTitle}
            </span>
          </div>
          <button
            onClick={onClose}
            className="action-btn"
            style={{ padding: '6px 8px', border: 'none', background: 'transparent' }}
            title={t.common.close}
            aria-label={t.common.close}
          >
            <X size={22} />
          </button>
        </div>

        <div className="settings-content">
          {/* Language Selection Section */}
          <div className="settings-section">
            <div className="section-title">
              <Globe size={14} style={{ display: 'inline', marginRight: 6 }} />
              {t.settings.languageSectionTitle}
            </div>

            <div className="form-group">
              <label className="form-label" style={{ color: '#94a3b8' }}>
                {t.settings.languageLabel}
              </label>
              <select
                className="form-select"
                style={inputStyle}
                value={selectedLang}
                onChange={(e) => {
                  const newLang = e.target.value as Language;
                  setFormData((prev) => ({
                    ...prev,
                    general: {
                      ...prev.general,
                      language: newLang,
                    },
                  }));
                }}
              >
                <option value="en-US" style={{ background: '#181e2e', color: '#f8fafc' }}>
                  {t.settings.languages.enUS}
                </option>
                <option value="en-GB" style={{ background: '#181e2e', color: '#f8fafc' }}>
                  {t.settings.languages.enGB}
                </option>
                <option value="ja" style={{ background: '#181e2e', color: '#f8fafc' }}>
                  {t.settings.languages.ja}
                </option>
              </select>
            </div>
          </div>

          {/* Local AI Backend Section (Step 3.6) */}
          <div className="settings-section">
            <div className="section-title">
              <HardDrive size={14} style={{ display: 'inline', marginRight: 6 }} />
              {t.settings.aiSectionTitle}
            </div>

            {/* Backend Provider Selector */}
            <div className="form-group">
              <label className="form-label" style={{ color: '#94a3b8' }}>
                {t.settings.aiBackendLabel}
              </label>
              <select
                className="form-select"
                style={inputStyle}
                value={activeBackend}
                onChange={(e) => {
                  const nextBackend: AiBackendKind =
                    e.target.value === 'openai_compatible' ? 'openai_compatible' : 'ollama';
                  checkRequestSeqRef.current += 1;
                  setIsCheckingBackend(false);
                  setAiStatus(null);
                  setAuthStatus(null);
                  setAiSaveError(null);
                  setAuthFeedback(null);
                  setBearerTokenInput('');
                  const nextAi = withProviderSwitched(latestAiConfigRef.current, nextBackend);
                  latestAiConfigRef.current = nextAi;
                  const nextEndpoint = getEndpointForBackend(nextAi, nextBackend);
                  setFormData((prev) => ({
                    ...prev,
                    ai: withProviderSwitched(prev.ai, nextBackend),
                  }));
                  fetchBackendStatus(nextBackend, nextEndpoint);
                }}
              >
                <option value="ollama" style={{ background: '#181e2e', color: '#f8fafc' }}>
                  {t.settings.aiBackendOllamaOption}
                </option>
                <option
                  value="openai_compatible"
                  style={{ background: '#181e2e', color: '#f8fafc' }}
                >
                  {t.settings.aiBackendOpenAiCompatOption}
                </option>
              </select>
            </div>

            {/* Connection Status Card */}
            {(() => {
              const currentEndpoint = getEndpointForBackend(formData.ai, activeBackend);
              const effectiveAiStatus = resolveEffectiveAiStatus(
                aiStatus,
                activeBackend,
                currentEndpoint
              );
              const connState = effectiveAiStatus?.state ?? 'disconnected';
              const isConnected = connState === 'connected';
              const isPolicyOrUnauthorized =
                connState === 'policy_blocked' || connState === 'unauthorized';
              const backendLabel =
                activeBackend === 'openai_compatible'
                  ? t.settings.aiBackendOpenAiCompatOption
                  : t.settings.aiBackendOllamaOption;

              const statusBg = isConnected
                ? 'rgba(16, 185, 129, 0.15)'
                : connState === 'unauthorized'
                  ? 'rgba(245, 158, 11, 0.15)'
                  : 'rgba(244, 63, 94, 0.15)';
              const statusBorder = isConnected
                ? 'rgba(16, 185, 129, 0.4)'
                : connState === 'unauthorized'
                  ? 'rgba(245, 158, 11, 0.4)'
                  : 'rgba(244, 63, 94, 0.4)';

              let statusText = t.settings.aiStatusDisconnected;
              if (connState === 'connected' && effectiveAiStatus) {
                statusText = t.settings.aiStatusConnected(
                  backendLabel,
                  effectiveAiStatus.server_version || '-',
                  effectiveAiStatus.models.length,
                  effectiveAiStatus.latency_ms ?? 0
                );
              } else if (connState === 'unauthorized') {
                statusText = t.settings.aiStatusUnauthorized;
              } else if (connState === 'policy_blocked') {
                statusText = t.settings.aiStatusPolicyBlocked;
              } else if (connState === 'error') {
                statusText = t.settings.aiStatusError;
              }

              return (
                <>
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      padding: '10px 14px',
                      background: statusBg,
                      border: `1px solid ${statusBorder}`,
                      borderRadius: '8px',
                      fontSize: '13px',
                    }}
                  >
                    <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
                      {isConnected ? (
                        <CheckCircle2 size={16} style={{ color: '#10b981' }} />
                      ) : isPolicyOrUnauthorized ? (
                        <ShieldAlert
                          size={16}
                          style={{
                            color: connState === 'unauthorized' ? '#f59e0b' : '#f43f5e',
                          }}
                        />
                      ) : (
                        <AlertCircle size={16} style={{ color: '#f43f5e' }} />
                      )}
                      <div>
                        <div style={{ fontWeight: 600, color: '#f8fafc' }}>{statusText}</div>
                      </div>
                    </div>

                    <button
                      type="button"
                      onClick={() => fetchBackendStatus(activeBackend, currentEndpoint)}
                      disabled={isCheckingBackend}
                      className="btn-secondary"
                      style={{ padding: '6px 10px', fontSize: '12px' }}
                    >
                      <RefreshCw size={12} className={isCheckingBackend ? 'animate-spin' : ''} />
                      <span>{t.settings.aiCheckConnectionBtn}</span>
                    </button>
                  </div>

                  {effectiveAiStatus?.error && (
                    <div
                      style={{
                        marginTop: '10px',
                        padding: '10px 12px',
                        fontSize: '12px',
                        color: '#fecdd3',
                        border: '1px solid rgba(244, 63, 94, 0.35)',
                        background: 'rgba(136, 19, 55, 0.25)',
                        borderRadius: '6px',
                        lineHeight: 1.5,
                      }}
                    >
                      <div style={{ fontWeight: 600, marginBottom: '2px' }}>
                        [{effectiveAiStatus.error.code}]
                      </div>
                      <div>{effectiveAiStatus.error.message}</div>
                    </div>
                  )}

                  {isConnected && effectiveAiStatus && effectiveAiStatus.models.length === 0 && (
                    <div
                      style={{
                        marginTop: '10px',
                        padding: '10px 12px',
                        fontSize: '12px',
                        color: '#fde68a',
                        border: '1px solid rgba(245, 158, 11, 0.35)',
                        background: 'rgba(245, 158, 11, 0.12)',
                        borderRadius: '6px',
                        lineHeight: 1.5,
                      }}
                    >
                      {t.settings.aiNoModelsWarning}
                    </div>
                  )}

                  {!isConnected && !effectiveAiStatus?.error && activeBackend === 'ollama' && (
                    <div
                      style={{
                        marginTop: '10px',
                        padding: '10px 12px',
                        fontSize: '12px',
                        color: '#94a3b8',
                        border: '1px dashed rgba(244, 63, 94, 0.3)',
                        background: 'rgba(0, 0, 0, 0.4)',
                        borderRadius: '6px',
                        lineHeight: 1.6,
                      }}
                    >
                      {t.settings.ollamaHint}
                    </div>
                  )}
                </>
              );
            })()}

            {/* Endpoint Input */}
            {(() => {
              const currentEndpoint = getEndpointForBackend(formData.ai, activeBackend);
              const endpointValidation = validateLocalAiEndpoint(currentEndpoint);
              const endpointLabel =
                activeBackend === 'openai_compatible'
                  ? t.settings.openAiCompatEndpointLabel
                  : t.settings.ollamaEndpointLabel;
              const endpointPlaceholder =
                activeBackend === 'openai_compatible'
                  ? 'http://127.0.0.1:1234/v1'
                  : 'http://127.0.0.1:11434';

              return (
                <>
                  <div className="form-group" style={{ marginTop: '12px' }}>
                    <label className="form-label" style={{ color: '#94a3b8' }}>
                      {endpointLabel}
                    </label>
                    <input
                      type="text"
                      className="form-input"
                      style={inputStyle}
                      placeholder={endpointPlaceholder}
                      value={currentEndpoint}
                      onChange={(e) => {
                        const val = e.target.value;
                        checkRequestSeqRef.current += 1;
                        setIsCheckingBackend(false);
                        setAiStatus(null);
                        setAiSaveError(null);
                        latestAiConfigRef.current = withBackendEndpoint(
                          latestAiConfigRef.current,
                          activeBackend,
                          val
                        );
                        setFormData((prev) => ({
                          ...prev,
                          ai: withBackendEndpoint(prev.ai, activeBackend, val),
                        }));
                      }}
                    />
                  </div>

                  {/* Legacy localhost detection + explicit 1-click migration (D-P0-05) */}
                  {endpointValidation.isLegacyLocalhost && (
                    <div
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'space-between',
                        gap: '10px',
                        padding: '10px 12px',
                        marginTop: '-4px',
                        marginBottom: '12px',
                        background: 'rgba(245, 158, 11, 0.14)',
                        border: '1px solid rgba(245, 158, 11, 0.4)',
                        borderRadius: '6px',
                        fontSize: '12px',
                        color: '#fbbf24',
                        lineHeight: 1.5,
                      }}
                    >
                      <div style={{ display: 'flex', alignItems: 'flex-start', gap: '8px' }}>
                        <AlertTriangle size={15} style={{ flexShrink: 0, marginTop: '2px' }} />
                        <div>
                          <div style={{ fontWeight: 600 }}>
                            {t.settings.aiLegacyLocalhostTitle}
                          </div>
                          <div>{t.settings.aiLegacyLocalhostDesc}</div>
                        </div>
                      </div>
                      <button
                        type="button"
                        onClick={handleMigrateLocalhost}
                        className="btn-secondary"
                        style={{
                          padding: '6px 10px',
                          fontSize: '12px',
                          whiteSpace: 'nowrap',
                          flexShrink: 0,
                        }}
                      >
                        <ArrowRight size={12} />
                        <span>{t.settings.aiMigrateLocalhostBtn}</span>
                      </button>
                    </div>
                  )}

                  {/* Non-legacy invalid endpoint warning (policy enforcement D-C1 / D-P0-04) */}
                  {!endpointValidation.valid && !endpointValidation.isLegacyLocalhost && (
                    <div
                      style={{
                        display: 'flex',
                        alignItems: 'flex-start',
                        gap: '8px',
                        padding: '8px 12px',
                        marginTop: '-4px',
                        marginBottom: '12px',
                        background: 'rgba(244, 63, 94, 0.12)',
                        border: '1px solid rgba(244, 63, 94, 0.35)',
                        borderRadius: '6px',
                        fontSize: '12px',
                        color: '#fda4af',
                        lineHeight: 1.5,
                      }}
                    >
                      <ShieldAlert size={15} style={{ flexShrink: 0, marginTop: '2px' }} />
                      <div>
                        <div>{t.settings.ollamaRemoteWarning}</div>
                        {endpointValidation.error && (
                          <div style={{ marginTop: '2px', opacity: 0.9 }}>
                            {endpointValidation.error}
                          </div>
                        )}
                      </div>
                    </div>
                  )}

                  {aiSaveError && (
                    <div
                      style={{
                        padding: '8px 12px',
                        marginBottom: '12px',
                        background: 'rgba(244, 63, 94, 0.15)',
                        border: '1px solid rgba(244, 63, 94, 0.45)',
                        borderRadius: '6px',
                        fontSize: '12px',
                        color: '#fecdd3',
                      }}
                    >
                      {aiSaveError}
                    </div>
                  )}
                </>
              );
            })()}

            {/* Model Selector */}
            {(() => {
              const currentEndpoint = getEndpointForBackend(formData.ai, activeBackend);
              const effectiveAiStatus = resolveEffectiveAiStatus(
                aiStatus,
                activeBackend,
                currentEndpoint
              );
              const currentModel = getModelForBackend(formData.ai, activeBackend);
              const modelLabel =
                activeBackend === 'openai_compatible'
                  ? t.settings.openAiCompatModelLabel
                  : t.settings.ollamaModelLabel;
              const modelList = resolveEffectiveModelList(effectiveAiStatus);
              const hasSelectedInList = modelList.some((m) => m.id === currentModel);

              return (
                <div className="form-group">
                  <label className="form-label" style={{ color: '#94a3b8' }}>
                    {modelLabel}
                  </label>
                  {modelList.length > 0 ? (
                    <select
                      className="form-select"
                      style={inputStyle}
                      value={hasSelectedInList ? currentModel : ''}
                      onChange={(e) => {
                        const val = e.target.value;
                        setFormData((prev) => ({
                          ...prev,
                          ai: withBackendModel(prev.ai, activeBackend, val),
                        }));
                      }}
                    >
                      {!hasSelectedInList && (
                        <option
                          value=""
                          disabled
                          style={{ background: '#181e2e', color: '#94a3b8' }}
                        >
                          -- Select model --
                        </option>
                      )}
                      {modelList.map((model) => (
                        <option
                          key={model.id}
                          value={model.id}
                          style={{ background: '#181e2e', color: '#f8fafc' }}
                        >
                          {model.display_name || model.id}
                        </option>
                      ))}
                    </select>
                  ) : (
                    <input
                      type="text"
                      className="form-input"
                      style={inputStyle}
                      placeholder={
                        activeBackend === 'openai_compatible'
                          ? 'model-id'
                          : 'llama3.2 / deepseek-r1 / qwen2.5-coder'
                      }
                      value={currentModel}
                      onChange={(e) => {
                        const val = e.target.value;
                        setFormData((prev) => ({
                          ...prev,
                          ai: withBackendModel(prev.ai, activeBackend, val),
                        }));
                      }}
                    />
                  )}
                </div>
              );
            })()}

            {/* API Authentication Card (2-A: Rust-only credential store) */}
            {(() => {
              const currentEndpoint = getEndpointForBackend(formData.ai, activeBackend);
              const effectiveAiStatus = resolveEffectiveAiStatus(
                aiStatus,
                activeBackend,
                currentEndpoint
              );
              const effectiveAuthStatus = resolveEffectiveAuthStatus(
                authStatus,
                effectiveAiStatus
              );
              const isAuthConfigured = effectiveAuthStatus?.status === 'configured';
              return (
                <div
                  style={{
                    marginTop: '12px',
                    marginBottom: '14px',
                    padding: '12px',
                    background: 'rgba(15, 23, 42, 0.55)',
                    border: '1px solid rgba(56, 189, 248, 0.2)',
                    borderRadius: '8px',
                  }}
                >
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      marginBottom: '8px',
                    }}
                  >
                    <div
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        gap: '6px',
                        fontSize: '13px',
                        fontWeight: 600,
                        color: '#e2e8f0',
                      }}
                    >
                      <Key size={14} style={{ color: '#38bdf8' }} />
                      <span>{t.settings.aiAuthTitle}</span>
                    </div>
                    <span
                      style={{
                        fontSize: '11px',
                        padding: '2px 8px',
                        borderRadius: '9999px',
                        background: isAuthConfigured
                          ? 'rgba(16, 185, 129, 0.18)'
                          : 'rgba(148, 163, 184, 0.15)',
                        color: isAuthConfigured ? '#6ee7b7' : '#cbd5e1',
                        border: `1px solid ${
                          isAuthConfigured
                            ? 'rgba(16, 185, 129, 0.4)'
                            : 'rgba(148, 163, 184, 0.25)'
                        }`,
                      }}
                    >
                      {isAuthConfigured
                        ? t.settings.aiAuthConfiguredBadge
                        : t.settings.aiAuthNotRequiredBadge}
                    </span>
                  </div>

                  <div style={{ display: 'flex', gap: '8px', alignItems: 'center' }}>
                    <input
                      type="password"
                      autoComplete="off"
                      className="form-input"
                      style={{ ...inputStyle, flex: 1 }}
                      placeholder={t.settings.aiAuthPlaceholder}
                      value={bearerTokenInput}
                      onChange={(e) => {
                        setAuthFeedback(null);
                        setBearerTokenInput(e.target.value);
                      }}
                    />
                    <button
                      type="button"
                      onClick={handleSaveAuth}
                      disabled={isSavingAuth || bearerTokenInput.trim() === ''}
                      className="btn-secondary"
                      style={{ padding: '7px 12px', fontSize: '12px', whiteSpace: 'nowrap' }}
                    >
                      {t.settings.aiAuthSaveBtn}
                    </button>
                    {isAuthConfigured && (
                      <button
                        type="button"
                        onClick={handleClearAuth}
                        disabled={isSavingAuth}
                        className="btn-secondary"
                        style={{ padding: '7px 12px', fontSize: '12px', whiteSpace: 'nowrap' }}
                      >
                        {t.settings.aiAuthClearBtn}
                      </button>
                    )}
                  </div>

                  <div
                    style={{
                      marginTop: '6px',
                      fontSize: '11px',
                      color: '#94a3b8',
                      lineHeight: 1.5,
                    }}
                  >
                    {t.settings.aiAuthHint}
                  </div>
                  {authFeedback && (
                    <div style={{ marginTop: '4px', fontSize: '11px', color: '#7dd3fc' }}>
                      {authFeedback}
                    </div>
                  )}
                </div>
              );
            })()}

            <div className="form-group">
              <label className="form-label" style={{ color: '#94a3b8' }}>{t.settings.temperatureLabel(formData.ai.temperature)}</label>
              <input
                type="range"
                min="0.0"
                max="1.0"
                step="0.05"
                value={formData.ai.temperature}
                onChange={(e) => {
                  const val = parseFloat(e.target.value);
                  setFormData((prev) => ({
                    ...prev,
                    ai: { ...prev.ai, temperature: isNaN(val) ? 0.2 : val },
                  }));
                }}
              />
            </div>

            {/* Project Specific Rules Toggle */}
            <div style={{
              display: 'flex',
              alignItems: 'flex-start',
              justifyContent: 'space-between',
              padding: '12px 14px',
              background: 'rgba(255, 255, 255, 0.02)',
              border: '1px solid rgba(255, 255, 255, 0.06)',
              borderRadius: '8px',
              marginTop: '12px',
            }}>
              <div style={{ paddingRight: '16px' }}>
                <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px' }}>
                  {selectedLang === 'ja' ? 'プロジェクト個別 & グローバル共通 AI ルール' : 'Project & Global Common AI Rules'}
                </div>
                <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                  {selectedLang === 'ja'
                    ? 'リポジトリ内では上位ルートの .waddle/rules_ja.md (日本語) / rules.md (英語) を最優先し、プロジェクト外では ~/.config/waddle/ のグローバル共通ルールを自動検知してAIへ注入します'
                    : 'Prioritizes project .waddle/rules.md (US/UK) / rules_ja.md (JA) in repos, and falls back to global common rules in ~/.config/waddle/ outside projects'}
                </div>
              </div>
              <label className="toggle-switch" style={{ position: 'relative', display: 'inline-block', width: '44px', height: '24px', flexShrink: 0 }}>
                <input
                  type="checkbox"
                  checked={formData.ai.enable_project_rules ?? true}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setFormData((prev) => ({
                      ...prev,
                      ai: { ...prev.ai, enable_project_rules: checked },
                    }));
                  }}
                  style={{ opacity: 0, width: 0, height: 0 }}
                />
                <span style={{
                  position: 'absolute',
                  cursor: 'pointer',
                  top: 0, left: 0, right: 0, bottom: 0,
                  backgroundColor: (formData.ai.enable_project_rules ?? true) ? 'var(--accent)' : 'rgba(255, 255, 255, 0.2)',
                  borderRadius: '24px',
                  transition: '0.2s',
                }}>
                  <span style={{
                    position: 'absolute',
                    height: '18px',
                    width: '18px',
                    left: (formData.ai.enable_project_rules ?? true) ? '23px' : '3px',
                    bottom: '3px',
                    backgroundColor: '#fff',
                    borderRadius: '50%',
                    transition: '0.2s',
                  }} />
                </span>
              </label>
            </div>

            <div style={{
              display: 'flex',
              alignItems: 'flex-start',
              justifyContent: 'space-between',
              padding: '12px 14px',
              background: 'rgba(255, 255, 255, 0.02)',
              border: '1px solid rgba(255, 255, 255, 0.06)',
              borderRadius: '8px',
              marginTop: '12px',
            }}>
              <div style={{ paddingRight: '16px' }}>
                <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px' }}>
                  {selectedLang === 'ja' ? 'Agent Run 開始時に承認残骸をリセット' : 'Reset stale approvals on Agent Run start'}
                </div>
                <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                  {selectedLang === 'ja'
                    ? '新しい Agent Run の開始前に期限切れを掃除したうえで、終了済み run の承認チケットをメモリと承認リストから整理します（監査ログと進行中の Pipeline 承認は保持します）'
                    : 'Sweeps expired approvals and clears tickets from finished runs before starting a new Agent Run (audit logs and active Pipeline approvals are preserved)'}
                </div>
              </div>
              <label className="toggle-switch" style={{ position: 'relative', display: 'inline-block', width: '44px', height: '24px', flexShrink: 0 }}>
                <input
                  type="checkbox"
                  checked={formData.ai.agent_reset_approvals_on_run_start ?? true}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setFormData((prev) => ({
                      ...prev,
                      ai: { ...prev.ai, agent_reset_approvals_on_run_start: checked },
                    }));
                  }}
                  style={{ opacity: 0, width: 0, height: 0 }}
                />
                <span style={{
                  position: 'absolute',
                  cursor: 'pointer',
                  top: 0, left: 0, right: 0, bottom: 0,
                  backgroundColor: (formData.ai.agent_reset_approvals_on_run_start ?? true) ? 'var(--accent)' : 'rgba(255, 255, 255, 0.2)',
                  borderRadius: '24px',
                  transition: '0.2s',
                }}>
                  <span style={{
                    position: 'absolute',
                    height: '18px',
                    width: '18px',
                    left: (formData.ai.agent_reset_approvals_on_run_start ?? true) ? '23px' : '3px',
                    bottom: '3px',
                    backgroundColor: '#fff',
                    borderRadius: '50%',
                    transition: '0.2s',
                  }} />
                </span>
              </label>
            </div>

            {/* D-P10-16: File creation & tee opt-in permissions (4 independent toggles) */}
            <div
              data-testid="settings-file-write-policy-section"
              style={{
                padding: '12px',
                background: 'rgba(15, 23, 42, 0.45)',
                border: '1px solid rgba(255, 255, 255, 0.08)',
                borderRadius: '8px',
                marginTop: '12px',
                display: 'flex',
                flexDirection: 'column',
                gap: '12px',
              }}
            >
              <div>
                <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px' }}>
                  {t.settings.fileWritePolicyTitle}
                </div>
                <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                  {t.settings.fileWritePolicyHint}
                </div>
              </div>

              {(
                [
                  {
                    group: t.settings.fileWriteAgentGroup,
                    items: [
                      {
                        key: 'agent_allow_file_creation' as const,
                        testId: 'toggle-agent-allow-file-creation',
                        label: t.settings.agentAllowFileCreationLabel,
                        desc: t.settings.agentAllowFileCreationDesc,
                      },
                      {
                        key: 'agent_allow_tee' as const,
                        testId: 'toggle-agent-allow-tee',
                        label: t.settings.agentAllowTeeLabel,
                        desc: t.settings.agentAllowTeeDesc,
                      },
                    ],
                  },
                  {
                    group: t.settings.fileWritePipelineGroup,
                    items: [
                      {
                        key: 'pipeline_allow_file_creation' as const,
                        testId: 'toggle-pipeline-allow-file-creation',
                        label: t.settings.pipelineAllowFileCreationLabel,
                        desc: t.settings.pipelineAllowFileCreationDesc,
                      },
                      {
                        key: 'pipeline_allow_tee' as const,
                        testId: 'toggle-pipeline-allow-tee',
                        label: t.settings.pipelineAllowTeeLabel,
                        desc: t.settings.pipelineAllowTeeDesc,
                      },
                    ],
                  },
                ]
              ).map(({ group, items }) => (
                <div
                  key={group}
                  style={{
                    display: 'flex',
                    flexDirection: 'column',
                    gap: '10px',
                    paddingTop: '8px',
                    borderTop: '1px solid rgba(255, 255, 255, 0.06)',
                  }}
                >
                  <div style={{ fontSize: '11px', fontWeight: 700, color: '#cbd5e1', letterSpacing: '0.04em', textTransform: 'uppercase' }}>
                    {group}
                  </div>
                  {items.map((item) => {
                    const checked = Boolean(formData.ai[item.key] ?? false);
                    return (
                      <div
                        key={item.key}
                        style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'flex-start', gap: '12px' }}
                      >
                        <div style={{ paddingRight: '12px' }}>
                          <div style={{ fontSize: '12.5px', fontWeight: 600, color: '#f1f5f9', marginBottom: '2px' }}>
                            {item.label}
                          </div>
                          <div style={{ fontSize: '11.5px', color: '#94a3b8', lineHeight: 1.45 }}>
                            {item.desc}
                          </div>
                        </div>
                        <label className="toggle-switch" style={{ position: 'relative', display: 'inline-block', width: '44px', height: '24px', flexShrink: 0 }}>
                          <input
                            type="checkbox"
                            data-testid={item.testId}
                            checked={checked}
                            onChange={(e) => {
                              const nextChecked = e.target.checked;
                              setFormData((prev) => ({
                                ...prev,
                                ai: { ...prev.ai, [item.key]: nextChecked },
                              }));
                            }}
                            style={{ opacity: 0, width: 0, height: 0 }}
                          />
                          <span style={{
                            position: 'absolute',
                            cursor: 'pointer',
                            top: 0, left: 0, right: 0, bottom: 0,
                            backgroundColor: checked ? 'var(--accent)' : 'rgba(255, 255, 255, 0.2)',
                            borderRadius: '24px',
                            transition: '0.2s',
                          }}>
                            <span style={{
                              position: 'absolute',
                              height: '18px',
                              width: '18px',
                              left: checked ? '23px' : '3px',
                              bottom: '3px',
                              backgroundColor: '#fff',
                              borderRadius: '50%',
                              transition: '0.2s',
                            }} />
                          </span>
                        </label>
                      </div>
                    );
                  })}
                </div>
              ))}
            </div>
          </div>

          {/* Terminal Appearance Section */}
          <div className="settings-section">
            <div className="section-title">
              <TermIcon size={14} style={{ display: 'inline', marginRight: 6 }} />
              {t.settings.terminalSectionTitle}
            </div>

            {/* Color Theme Selection */}
            {(() => {
              const neonThemes = Object.values(THEMES).filter((th) => th.category === 'neon');
              const classicThemes = Object.values(THEMES).filter((th) => th.category !== 'neon');
              const currentTheme = THEMES[formData.terminal.theme] || THEMES.waddle_dark;
              const isNeon = currentTheme.category === 'neon';

              return (
                <div className="form-group">
                  <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: '6px' }}>
                    <label className="form-label" style={{ color: '#94a3b8', margin: 0 }}>{t.settings.themeLabel}</label>
                    {isNeon && (
                      <span className="theme-neon-badge">
                        <Zap size={10} />
                        {t.settings.neonBadge}
                      </span>
                    )}
                  </div>
                  <select
                    className="form-select"
                    style={inputStyle}
                    value={formData.terminal.theme}
                    onChange={(e) => {
                      const val = e.target.value;
                      setFormData((prev) => ({
                        ...prev,
                        terminal: { ...prev.terminal, theme: val },
                      }));
                    }}
                  >
                    <optgroup label={t.settings.neonThemesGroup}>
                      {neonThemes.map((th) => (
                        <option key={th.id} value={th.id} style={{ background: '#181e2e', color: '#f8fafc' }}>
                          {th.name}
                        </option>
                      ))}
                    </optgroup>
                    <optgroup label={t.settings.classicThemesGroup}>
                      {classicThemes.map((th) => (
                        <option key={th.id} value={th.id} style={{ background: '#181e2e', color: '#f8fafc' }}>
                          {th.name}
                        </option>
                      ))}
                    </optgroup>
                  </select>

                  {/* Live Theme Preview Box */}
                  <div className={`theme-preview-card ${isNeon ? 'is-neon' : ''}`}>
                    {currentTheme.description && (
                      <div className="theme-preview-desc">
                        {currentTheme.description}
                      </div>
                    )}
                    <div className="theme-preview-swatches">
                      <div className="theme-swatch" title={`UI Accent: ${currentTheme.ui.accent}`}>
                        <span
                          className="theme-swatch-dot glowing"
                          style={{
                            backgroundColor: currentTheme.ui.accent,
                            color: currentTheme.ui.accent,
                          }}
                        />
                        <span>Accent</span>
                      </div>
                      <div className="theme-swatch" title={`Cursor: ${currentTheme.terminal.cursor || currentTheme.ui.accent}`}>
                        <span
                          className="theme-swatch-dot"
                          style={{ backgroundColor: (currentTheme.terminal.cursor as string) || currentTheme.ui.accent }}
                        />
                        <span>Cursor</span>
                      </div>
                      <div className="theme-ansi-strip" title="ANSI Color Palette">
                        {[
                          currentTheme.terminal.red,
                          currentTheme.terminal.green,
                          currentTheme.terminal.yellow,
                          currentTheme.terminal.blue,
                          currentTheme.terminal.magenta,
                          currentTheme.terminal.cyan,
                        ].map((c, i) => (
                          <span
                            key={i}
                            className="theme-ansi-dot"
                            style={{ backgroundColor: c as string }}
                          />
                        ))}
                      </div>
                    </div>
                    {/* Live mini terminal prompt preview */}
                    <div
                      className="theme-mini-terminal"
                      style={{
                        backgroundColor: (currentTheme.terminal.background as string) || '#0a0a0a',
                        color: (currentTheme.terminal.foreground as string) || '#ffffff',
                      }}
                    >
                      <span style={{ color: currentTheme.ui.accent }}>~/waddle</span>
                      <span style={{ color: (currentTheme.terminal.green as string) || currentTheme.ui.accent }}>❯</span>
                      <span>git status</span>
                      <span
                        style={{
                          display: 'inline-block',
                          width: '7px',
                          height: '13px',
                          backgroundColor: (currentTheme.terminal.cursor as string) || currentTheme.ui.accent,
                          boxShadow: `0 0 6px ${currentTheme.ui.accent}`,
                          marginLeft: '2px',
                        }}
                      />
                    </div>
                  </div>
                </div>
              );
            })()}

            {/* Font Selection */}
            <div className="form-group">
              <label className="form-label" style={{ color: '#94a3b8', display: 'flex', alignItems: 'center', gap: '4px' }}>
                <Type size={13} />
                <span>{t.settings.fontLabel}</span>
              </label>

              <select
                className="form-select"
                style={inputStyle}
                value={isCustomFont ? 'custom' : formData.terminal.font_family}
                onChange={(e) => {
                  const val = e.target.value;
                  if (val === 'custom') {
                    setIsCustomFont(true);
                  } else {
                    setIsCustomFont(false);
                    setFormData((prev) => ({
                      ...prev,
                      terminal: { ...prev.terminal, font_family: val },
                    }));
                  }
                }}
              >
                {getFontOptions(selectedLang).map((f) => (
                  <option key={f.value} value={f.value} style={{ background: '#181e2e', color: '#f8fafc' }}>
                    {f.label}
                  </option>
                ))}
              </select>

              {isCustomFont && (
                <input
                  type="text"
                  className="form-input"
                  style={{ ...inputStyle, marginTop: '6px' }}
                  placeholder={t.settings.customFontPlaceholder}
                  value={formData.terminal.font_family}
                  onChange={(e) => {
                    const val = e.target.value;
                    setFormData((prev) => ({
                      ...prev,
                      terminal: { ...prev.terminal, font_family: val },
                    }));
                  }}
                />
              )}

              {/* Font Preview */}
              <div
                style={{
                  background: 'rgba(0, 0, 0, 0.4)',
                  border: '1px solid var(--border)',
                  borderRadius: '6px',
                  padding: '8px 12px 16px',
                  fontFamily: formData.terminal.font_family,
                  fontSize: `${formData.terminal.font_size}px`,
                  color: 'var(--accent)',
                  marginTop: '4px',
                  overflowX: 'auto',
                }}
              >
                <div> /home/user/project  main*    ⚡</div>
                <div style={{ color: 'var(--fg-muted)', fontSize: '11px', marginTop: '2px' }}>
                  const code = (x: number) =&gt; x &gt;= 42 != null;
                </div>
              </div>
            </div>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: '12px' }}>
              <div className="form-group">
                <label className="form-label" style={{ color: '#94a3b8' }}>{t.settings.fontSizeLabel}</label>
                <input
                  type="number"
                  className="form-input"
                  style={inputStyle}
                  min={10}
                  max={32}
                  value={formData.terminal.font_size || ''}
                  onChange={(e) => {
                    const val = parseInt(e.target.value, 10);
                    setFormData((prev) => ({
                      ...prev,
                      terminal: {
                        ...prev.terminal,
                        font_size: isNaN(val) ? 0 : val,
                      },
                    }));
                  }}
                  onBlur={() => {
                    setFormData((prev) => ({
                      ...prev,
                      terminal: {
                        ...prev.terminal,
                        font_size: Math.max(10, Math.min(32, prev.terminal.font_size || 14)),
                      },
                    }));
                  }}
                />
              </div>

              <div className="form-group">
                <label className="form-label" style={{ color: '#94a3b8' }}>{t.settings.cursorStyleLabel}</label>
                <select
                  className="form-select"
                  style={inputStyle}
                  value={formData.terminal.cursor_style}
                  onChange={(e) => {
                    const val = e.target.value as any;
                    setFormData((prev) => ({
                      ...prev,
                      terminal: {
                        ...prev.terminal,
                        cursor_style: val,
                      },
                    }));
                  }}
                >
                  <option value="block" style={{ background: '#181e2e', color: '#f8fafc' }}>{t.settings.cursorBlock}</option>
                  <option value="underline" style={{ background: '#181e2e', color: '#f8fafc' }}>{t.settings.cursorUnderline}</option>
                  <option value="bar" style={{ background: '#181e2e', color: '#f8fafc' }}>{t.settings.cursorBar}</option>
                </select>
              </div>
            </div>

            {/* Wallpaper & Background Image Section */}
            <div className="form-group" style={{ marginTop: '10px' }}>
              <label className="form-label" style={{ color: '#94a3b8', display: 'flex', alignItems: 'center', gap: '4px' }}>
                <ImageIcon size={13} />
                <span>{t.settings.wallpaperLabel}</span>
              </label>

              <select
                className="form-select"
                style={inputStyle}
                value={bgMode}
                onChange={(e) => handleBgModeChange(e.target.value as any)}
              >
                <option value="none" style={{ background: '#181e2e', color: '#f8fafc' }}>{t.settings.wallpaperNone}</option>
                <option value="preset_cyberpunk" style={{ background: '#181e2e', color: '#f8fafc' }}>{t.settings.wallpaperOfficial}</option>
                <option value="custom" style={{ background: '#181e2e', color: '#f8fafc' }}>{t.settings.wallpaperCustom}</option>
              </select>

              {/* Prominent Wallpaper Drag & Drop Zone */}
              <div
                onDragOver={(e) => {
                  e.preventDefault();
                  setIsDraggingOver(true);
                }}
                onDragLeave={() => setIsDraggingOver(false)}
                onDrop={handleDrop}
                onClick={handleBrowseClick}
                style={{
                  display: 'flex',
                  flexDirection: 'column',
                  alignItems: 'center',
                  justifyContent: 'center',
                  gap: '6px',
                  marginTop: '8px',
                  padding: '14px 12px',
                  borderRadius: '8px',
                  border: isDraggingOver
                    ? '2px dashed var(--accent, #38bdf8)'
                    : '1px dashed rgba(56, 189, 248, 0.3)',
                  backgroundColor: isDraggingOver
                    ? 'rgba(56, 189, 248, 0.14)'
                    : 'rgba(24, 30, 46, 0.6)',
                  cursor: 'pointer',
                  transition: 'all 0.2s ease',
                  textAlign: 'center',
                }}
                title="Drop image file here or click Browse"
              >
                <ImageIcon size={20} color="var(--accent, #38bdf8)" />
                <div style={{ fontSize: '12px', color: '#f8fafc', fontWeight: 500 }}>
                  {isDraggingOver
                    ? 'Drop image here to apply'
                    : customBgPath
                    ? customBgPath.split('/').pop()
                    : 'Drag & drop image here or click Browse'}
                </div>
                <div style={{ fontSize: '11px', color: '#94a3b8' }}>
                  Supports PNG, JPG, WebP (auto-saved to wallpapers)
                </div>
              </div>

              {bgMode === 'custom' && (
                <div style={{ marginTop: '6px' }}>
                  <div
                    onDragOver={(e) => {
                      e.preventDefault();
                      setIsDraggingOver(true);
                    }}
                    onDragLeave={() => setIsDraggingOver(false)}
                    onDrop={handleDrop}
                    style={{
                      display: 'flex',
                      gap: '8px',
                      padding: '4px',
                      borderRadius: '6px',
                      border: isDraggingOver ? '2px dashed var(--accent, #38bdf8)' : '1px solid transparent',
                      backgroundColor: isDraggingOver ? 'rgba(56, 189, 248, 0.08)' : 'transparent',
                      transition: 'all 0.2s ease',
                    }}
                  >
                    <input
                      type="text"
                      className="form-input"
                      style={{ ...inputStyle, flex: 1 }}
                      placeholder={t.settings.wallpaperCustomPlaceholder}
                      value={customBgPath}
                      onChange={(e) => handleCustomPathChange(e.target.value)}
                    />
                    <input
                      type="file"
                      ref={fileInputRef}
                      accept="image/*"
                      style={{ display: 'none' }}
                      onChange={handleFileSelect}
                    />
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ background: '#1b2234', color: '#f8fafc', whiteSpace: 'nowrap' }}
                      onClick={handleBrowseClick}
                      title={t.common.browse}
                    >
                      <FolderOpen size={14} />
                      <span>{t.common.browse}</span>
                    </button>
                  </div>

                  {wallpaperError && (
                    <div
                      className="wallpaper-error-banner"
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        gap: '8px',
                        marginTop: '8px',
                        padding: '8px 12px',
                        backgroundColor: 'rgba(239, 68, 68, 0.15)',
                        border: '1px solid rgba(239, 68, 68, 0.4)',
                        borderRadius: '6px',
                        color: '#f87171',
                        fontSize: '12px',
                        lineHeight: '1.4',
                      }}
                    >
                      <AlertTriangle size={15} style={{ flexShrink: 0 }} />
                      <span>{wallpaperError}</span>
                    </div>
                  )}
                </div>
              )}

              {bgMode !== 'none' && (
                <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: '12px', marginTop: '8px' }}>
                  <div className="form-group">
                    <label className="form-label" style={{ color: '#94a3b8' }}>
                      {t.settings.wallpaperOpacityLabel(Math.round((formData.terminal.background_opacity ?? 0.85) * 100))}
                    </label>
                    <input
                      type="range"
                      min="0.1"
                      max="1.0"
                      step="0.05"
                      value={formData.terminal.background_opacity ?? 0.85}
                      onChange={(e) => {
                        const val = parseFloat(e.target.value);
                        const opacity = isNaN(val) ? 0.85 : val;
                        document.documentElement.style.setProperty('--live-wallpaper-opacity', String(opacity));
                        document.documentElement.style.setProperty('--live-wallpaper-contrast-opacity', String(Math.max(0.2, 1 - opacity)));
                        setFormData((prev) => ({
                          ...prev,
                          terminal: {
                            ...prev.terminal,
                            background_opacity: opacity,
                          },
                        }));
                      }}
                    />
                  </div>

                  <div className="form-group">
                    <label className="form-label" style={{ color: '#94a3b8' }}>
                      {t.settings.wallpaperBlurLabel(formData.terminal.background_blur ?? 0)}
                    </label>
                    <input
                      type="range"
                      min="0"
                      max="20"
                      step="1"
                      value={formData.terminal.background_blur ?? 0}
                      onChange={(e) => {
                        const val = parseInt(e.target.value, 10);
                        const blur = isNaN(val) ? 0 : val;
                        document.documentElement.style.setProperty('--live-wallpaper-blur', `${Math.min(blur, 10)}px`);
                        setFormData((prev) => ({
                          ...prev,
                          terminal: {
                            ...prev.terminal,
                            background_blur: blur,
                          },
                        }));
                      }}
                    />
                  </div>
                </div>
              )}
            </div>

            {/* Real-time Secret Masking Toggle */}
            <div style={{
              display: 'flex',
              alignItems: 'flex-start',
              justifyContent: 'space-between',
              padding: '12px 14px',
              background: 'rgba(255, 255, 255, 0.02)',
              border: '1px solid rgba(255, 255, 255, 0.06)',
              borderRadius: '8px',
              marginTop: '12px',
            }}>
              <div style={{ paddingRight: '16px' }}>
                <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px' }}>
                  {selectedLang === 'ja' ? 'リアルタイム機密情報マスク (Secret Masking)' : 'Real-time Secret Masking'}
                </div>
                <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                  {selectedLang === 'ja'
                    ? 'ターミナル出力中の AWSキー、GitHubトークン、Bearerトークン、SSH秘密鍵、パスワードを自動検知して伏字化します'
                    : 'Automatically mask AWS keys, GitHub tokens, Bearer tokens, private keys, and passwords from terminal screen output'}
                </div>
              </div>
              <label className="toggle-switch" style={{ position: 'relative', display: 'inline-block', width: '44px', height: '24px', flexShrink: 0 }}>
                <input
                  type="checkbox"
                  checked={formData.terminal.mask_secrets ?? true}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setFormData((prev) => ({
                      ...prev,
                      terminal: { ...prev.terminal, mask_secrets: checked },
                    }));
                  }}
                  style={{ opacity: 0, width: 0, height: 0 }}
                />
                <span style={{
                  position: 'absolute',
                  cursor: 'pointer',
                  top: 0, left: 0, right: 0, bottom: 0,
                  backgroundColor: (formData.terminal.mask_secrets ?? true) ? 'var(--accent)' : 'rgba(255, 255, 255, 0.2)',
                  borderRadius: '24px',
                  transition: '0.2s',
                }}>
                  <span style={{
                    position: 'absolute',
                    height: '18px',
                    width: '18px',
                    left: (formData.terminal.mask_secrets ?? true) ? '23px' : '3px',
                    bottom: '3px',
                    backgroundColor: '#fff',
                    borderRadius: '50%',
                    transition: '0.2s',
                  }} />
                </span>
              </label>
            </div>

            {/* Watchdog Master Toggle (Phase 5 Step 5.5) */}
            <div style={{
              display: 'flex',
              alignItems: 'flex-start',
              justifyContent: 'space-between',
              padding: '12px 14px',
              background: 'rgba(255, 255, 255, 0.02)',
              border: '1px solid rgba(255, 255, 255, 0.06)',
              borderRadius: '8px',
              marginTop: '10px',
            }}>
              <div style={{ paddingRight: '16px' }}>
                <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px' }}>
                  {selectedLang === 'ja' ? 'Watchdog エラー監視 (Fatal Pattern Watchdog)' : 'Error Watchdog (Fatal Pattern Detection)'}
                </div>
                <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                  {selectedLang === 'ja'
                    ? '致命的な異常終了パターンを初回のみ検知・通知します（終了コード0・grep/diff・Ctrl+C・SIGPIPE は誤検知しません。OFF時は検知と通知を停止します）'
                    : 'Detects and notifies on first-occurrence fatal patterns only (ignores exit 0, grep/diff, Ctrl+C, and SIGPIPE; disabling stops detection and banners)'}
                </div>
              </div>
              <label className="toggle-switch" style={{ position: 'relative', display: 'inline-block', width: '44px', height: '24px', flexShrink: 0 }}>
                <input
                  type="checkbox"
                  aria-label="Watchdog enabled"
                  checked={formData.terminal.watchdog_enabled ?? true}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setFormData((prev) => ({
                      ...prev,
                      terminal: { ...prev.terminal, watchdog_enabled: checked },
                    }));
                  }}
                  style={{ opacity: 0, width: 0, height: 0 }}
                />
                <span style={{
                  position: 'absolute',
                  cursor: 'pointer',
                  top: 0, left: 0, right: 0, bottom: 0,
                  backgroundColor: (formData.terminal.watchdog_enabled ?? true) ? 'var(--accent)' : 'rgba(255, 255, 255, 0.2)',
                  borderRadius: '24px',
                  transition: '0.2s',
                }}>
                  <span style={{
                    position: 'absolute',
                    height: '18px',
                    width: '18px',
                    left: (formData.terminal.watchdog_enabled ?? true) ? '23px' : '3px',
                    bottom: '3px',
                    backgroundColor: '#fff',
                    borderRadius: '50%',
                    transition: '0.2s',
                  }} />
                </span>
              </label>
            </div>

            {/* Watchdog Auto-Analyze Sub-Toggle */}
            <div style={{
              display: 'flex',
              alignItems: 'flex-start',
              justifyContent: 'space-between',
              padding: '12px 14px',
              background: 'rgba(255, 255, 255, 0.02)',
              border: '1px solid rgba(255, 255, 255, 0.06)',
              borderRadius: '8px',
              marginTop: '10px',
              opacity: (formData.terminal.watchdog_enabled ?? true) ? 1 : 0.5,
            }}>
              <div style={{ paddingRight: '16px' }}>
                <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px' }}>
                  {selectedLang === 'ja' ? 'Watchdog 自動 AI 診断 (Auto-Analyze Fatal Errors)' : 'Watchdog Auto-Analyze'}
                </div>
                <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                  {selectedLang === 'ja'
                    ? '致命パターンの初回通知時に自動で AI 診断を実行します（OFF の場合は通知バナーの明示ボタン押下時のみ診断します）'
                    : 'Automatically run AI diagnosis on first fatal alert (when off, AI runs only on explicit user click)'}
                </div>
              </div>
              <label className="toggle-switch" style={{ position: 'relative', display: 'inline-block', width: '44px', height: '24px', flexShrink: 0 }}>
                <input
                  type="checkbox"
                  aria-label="Watchdog auto analyze"
                  disabled={!(formData.terminal.watchdog_enabled ?? true)}
                  checked={formData.terminal.watchdog_auto_analyze ?? true}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setFormData((prev) => ({
                      ...prev,
                      terminal: { ...prev.terminal, watchdog_auto_analyze: checked },
                    }));
                  }}
                  style={{ opacity: 0, width: 0, height: 0 }}
                />
                <span style={{
                  position: 'absolute',
                  cursor: (formData.terminal.watchdog_enabled ?? true) ? 'pointer' : 'not-allowed',
                  top: 0, left: 0, right: 0, bottom: 0,
                  backgroundColor: (formData.terminal.watchdog_enabled ?? true) && (formData.terminal.watchdog_auto_analyze ?? true) ? 'var(--accent)' : 'rgba(255, 255, 255, 0.2)',
                  borderRadius: '24px',
                  transition: '0.2s',
                }}>
                  <span style={{
                    position: 'absolute',
                    height: '18px',
                    width: '18px',
                    left: (formData.terminal.watchdog_auto_analyze ?? true) ? '23px' : '3px',
                    bottom: '3px',
                    backgroundColor: '#fff',
                    borderRadius: '50%',
                    transition: '0.2s',
                  }} />
                </span>
              </label>
            </div>

            {/* Shell Integration Mode Toggle (D-A1: default auto, D-C2: no user rc modification) */}
            <div style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              padding: '12px 14px',
              background: 'rgba(255, 255, 255, 0.02)',
              border: '1px solid rgba(255, 255, 255, 0.06)',
              borderRadius: '8px',
              marginTop: '10px',
            }}>
              <div style={{ paddingRight: '16px' }}>
                <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px' }}>
                  {selectedLang === 'ja' ? 'Shell Integration (コマンド計測・CWD 同期)' : 'Shell Integration (auto / off)'}
                </div>
                <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                  {selectedLang === 'ja'
                    ? 'Bash / Zsh / Fish 起動時に専用統合スクリプトを注入し、.bashrc / .zshrc / config.fish は直接書き換えません（既定: auto、新規タブから適用）'
                    : 'Injects Waddle scripts at shell startup without modifying .bashrc, .zshrc, or config.fish (default: auto, applies to new tabs/panes)'}
                </div>
              </div>
              <label className="toggle-switch" style={{ position: 'relative', display: 'inline-block', width: '44px', height: '24px', flexShrink: 0 }}>
                <input
                  id="settings-shell-integration-toggle"
                  data-testid="settings-shell-integration-toggle"
                  type="checkbox"
                  checked={(formData.terminal.shell_integration ?? 'auto') === 'auto'}
                  onChange={(e) => {
                    const nextMode = e.target.checked ? 'auto' : 'off';
                    setFormData((prev) => ({
                      ...prev,
                      terminal: { ...prev.terminal, shell_integration: nextMode },
                    }));
                  }}
                  style={{ opacity: 0, width: 0, height: 0 }}
                />
                <span style={{
                  position: 'absolute',
                  cursor: 'pointer',
                  top: 0, left: 0, right: 0, bottom: 0,
                  backgroundColor: (formData.terminal.shell_integration ?? 'auto') === 'auto' ? 'var(--accent)' : 'rgba(255, 255, 255, 0.2)',
                  borderRadius: '24px',
                  transition: '0.2s',
                }}>
                  <span style={{
                    position: 'absolute',
                    height: '18px',
                    width: '18px',
                    left: (formData.terminal.shell_integration ?? 'auto') === 'auto' ? '23px' : '3px',
                    bottom: '3px',
                    backgroundColor: '#fff',
                    borderRadius: '50%',
                    transition: '0.2s',
                  }} />
                </span>
              </label>
            </div>
          </div>

          {/* Git & GitHub Integration Section */}
          <div className="settings-section">
            <div className="section-title">
              <GitBranch size={14} style={{ display: 'inline', marginRight: 6 }} />
              {t.settings.gitSectionTitle}
            </div>

            {/* Git Integration Toggle */}
            <div style={{
              display: 'flex',
              alignItems: 'flex-start',
              justifyContent: 'space-between',
              padding: '12px 14px',
              background: 'rgba(255, 255, 255, 0.02)',
              border: '1px solid rgba(255, 255, 255, 0.06)',
              borderRadius: '8px',
              marginBottom: '10px',
            }}>
              <div style={{ paddingRight: '16px' }}>
                <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px' }}>
                  {t.settings.gitEnabledLabel}
                </div>
                <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                  {t.settings.gitEnabledDesc}
                </div>
              </div>
              <label className="toggle-switch" style={{ position: 'relative', display: 'inline-block', width: '44px', height: '24px', flexShrink: 0 }}>
                <input
                  type="checkbox"
                  checked={formData.git?.enabled ?? true}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setFormData((prev) => ({
                      ...prev,
                      git: {
                        enabled: checked,
                        restrict_to_github: prev.git?.restrict_to_github ?? true,
                      },
                    }));
                  }}
                  style={{ opacity: 0, width: 0, height: 0 }}
                />
                <span style={{
                  position: 'absolute',
                  cursor: 'pointer',
                  top: 0, left: 0, right: 0, bottom: 0,
                  backgroundColor: (formData.git?.enabled ?? true) ? 'var(--accent)' : 'rgba(255, 255, 255, 0.2)',
                  borderRadius: '24px',
                  transition: '0.2s',
                }}>
                  <span style={{
                    position: 'absolute',
                    height: '18px',
                    width: '18px',
                    left: (formData.git?.enabled ?? true) ? '23px' : '3px',
                    bottom: '3px',
                    backgroundColor: '#fff',
                    borderRadius: '50%',
                    transition: '0.2s',
                  }} />
                </span>
              </label>
            </div>

            {/* GitHub Only Policy Toggle */}
            <div style={{
              display: 'flex',
              alignItems: 'flex-start',
              justifyContent: 'space-between',
              padding: '12px 14px',
              background: 'rgba(255, 255, 255, 0.02)',
              border: '1px solid rgba(255, 255, 255, 0.06)',
              borderRadius: '8px',
            }}>
              <div style={{ paddingRight: '16px' }}>
                <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', display: 'flex', alignItems: 'center', gap: '6px', marginBottom: '4px' }}>
                  <ShieldCheck size={14} color="#38bdf8" />
                  <span>{t.settings.githubRestrictionLabel}</span>
                </div>
                <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                  {t.settings.githubRestrictionDesc}
                </div>
              </div>
              <label className="toggle-switch" style={{ position: 'relative', display: 'inline-block', width: '44px', height: '24px', flexShrink: 0 }}>
                <input
                  type="checkbox"
                  checked={formData.git?.restrict_to_github ?? true}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setFormData((prev) => ({
                      ...prev,
                      git: {
                        enabled: prev.git?.enabled ?? true,
                        restrict_to_github: checked,
                      },
                    }));
                  }}
                  style={{ opacity: 0, width: 0, height: 0 }}
                />
                <span style={{
                  position: 'absolute',
                  cursor: 'pointer',
                  top: 0, left: 0, right: 0, bottom: 0,
                  backgroundColor: (formData.git?.restrict_to_github ?? true) ? 'var(--accent)' : 'rgba(255, 255, 255, 0.2)',
                  borderRadius: '24px',
                  transition: '0.2s',
                }}>
                  <span style={{
                    position: 'absolute',
                    height: '18px',
                    width: '18px',
                    left: (formData.git?.restrict_to_github ?? true) ? '23px' : '3px',
                    bottom: '3px',
                    backgroundColor: '#fff',
                    borderRadius: '50%',
                    transition: '0.2s',
                  }} />
                </span>
              </label>
            </div>
          </div>

          {/* Kitty Graphics Protocol Section */}
          <div className="settings-section">
            <div className="section-title">
              <ImageIcon size={14} style={{ display: 'inline', marginRight: 6 }} />
              {t.settings.kittySectionTitle}
            </div>

            {/* Protocol Enabled Toggle */}
            <div style={{
              display: 'flex',
              alignItems: 'flex-start',
              justifyContent: 'space-between',
              padding: '12px 14px',
              background: 'rgba(255, 255, 255, 0.02)',
              border: '1px solid rgba(255, 255, 255, 0.06)',
              borderRadius: '8px',
              marginBottom: '10px',
            }}>
              <div style={{ paddingRight: '16px' }}>
                <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px' }}>
                  {t.settings.kittyEnabledLabel}
                </div>
                <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                  {t.settings.kittyEnabledDesc}
                </div>
              </div>
              <label className="toggle-switch" style={{ position: 'relative', display: 'inline-block', width: '44px', height: '24px', flexShrink: 0 }}>
                <input
                  type="checkbox"
                  id="toggle-kitty-enabled"
                  checked={formData.kitty_graphics?.enabled ?? true}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setFormData((prev) => ({
                      ...prev,
                      kitty_graphics: {
                        enabled: checked,
                        max_dimension: prev.kitty_graphics?.max_dimension ?? 4096,
                        max_payload_mb: prev.kitty_graphics?.max_payload_mb ?? 16,
                        cache_limit_mb: prev.kitty_graphics?.cache_limit_mb ?? 256,
                        allowed_dir: prev.kitty_graphics?.allowed_dir ?? '$HOME/Pictures',
                      },
                    }));
                  }}
                  style={{ opacity: 0, width: 0, height: 0 }}
                />
                <span style={{
                  position: 'absolute',
                  cursor: 'pointer',
                  top: 0, left: 0, right: 0, bottom: 0,
                  backgroundColor: (formData.kitty_graphics?.enabled ?? true) ? 'var(--accent)' : 'rgba(255, 255, 255, 0.2)',
                  borderRadius: '24px',
                  transition: '0.2s',
                }}>
                  <span style={{
                    position: 'absolute',
                    height: '18px',
                    width: '18px',
                    left: (formData.kitty_graphics?.enabled ?? true) ? '23px' : '3px',
                    bottom: '3px',
                    backgroundColor: '#fff',
                    borderRadius: '50%',
                    transition: '0.2s',
                  }} />
                </span>
              </label>
            </div>

            {/* Performance & Security Limits Grid */}
            <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(140px, 1fr))', gap: '10px', marginBottom: '12px' }}>
              <div className="form-group" style={{ margin: 0 }}>
                <label className="form-label" style={{ color: '#94a3b8', fontSize: '11px', display: 'flex', justifyContent: 'space-between' }}>
                  <span>{t.settings.kittyMaxDimensionLabel}</span>
                  <span style={{ color: 'var(--accent-blue)', fontWeight: 600 }}>{formData.kitty_graphics?.max_dimension ?? 4096}px</span>
                </label>
                <input
                  type="number"
                  id="input-kitty-max-dimension"
                  style={inputStyle}
                  min={1024}
                  max={8192}
                  step={512}
                  value={formData.kitty_graphics?.max_dimension || ''}
                  onChange={(e) => {
                    const val = parseInt(e.target.value, 10);
                    setFormData((prev) => ({
                      ...prev,
                      kitty_graphics: {
                        enabled: prev.kitty_graphics?.enabled ?? true,
                        max_dimension: isNaN(val) ? 0 : val,
                        max_payload_mb: prev.kitty_graphics?.max_payload_mb ?? 16,
                        cache_limit_mb: prev.kitty_graphics?.cache_limit_mb ?? 256,
                        allowed_dir: prev.kitty_graphics?.allowed_dir ?? '$HOME/Pictures',
                      },
                    }));
                  }}
                  onBlur={() => {
                    setFormData((prev) => ({
                      ...prev,
                      kitty_graphics: {
                        enabled: prev.kitty_graphics?.enabled ?? true,
                        max_dimension: Math.max(1024, Math.min(8192, prev.kitty_graphics?.max_dimension || 4096)),
                        max_payload_mb: prev.kitty_graphics?.max_payload_mb ?? 16,
                        cache_limit_mb: prev.kitty_graphics?.cache_limit_mb ?? 256,
                        allowed_dir: prev.kitty_graphics?.allowed_dir ?? '$HOME/Pictures',
                      },
                    }));
                  }}
                />
              </div>

              <div className="form-group" style={{ margin: 0 }}>
                <label className="form-label" style={{ color: '#94a3b8', fontSize: '11px', display: 'flex', justifyContent: 'space-between' }}>
                  <span>{t.settings.kittyMaxPayloadLabel}</span>
                  <span style={{ color: 'var(--accent-blue)', fontWeight: 600 }}>{formData.kitty_graphics?.max_payload_mb ?? 16}MB</span>
                </label>
                <input
                  type="number"
                  id="input-kitty-max-payload"
                  style={inputStyle}
                  min={4}
                  max={64}
                  step={4}
                  value={formData.kitty_graphics?.max_payload_mb || ''}
                  onChange={(e) => {
                    const val = parseInt(e.target.value, 10);
                    setFormData((prev) => ({
                      ...prev,
                      kitty_graphics: {
                        enabled: prev.kitty_graphics?.enabled ?? true,
                        max_dimension: prev.kitty_graphics?.max_dimension ?? 4096,
                        max_payload_mb: isNaN(val) ? 0 : val,
                        cache_limit_mb: prev.kitty_graphics?.cache_limit_mb ?? 256,
                        allowed_dir: prev.kitty_graphics?.allowed_dir ?? '$HOME/Pictures',
                      },
                    }));
                  }}
                  onBlur={() => {
                    setFormData((prev) => ({
                      ...prev,
                      kitty_graphics: {
                        enabled: prev.kitty_graphics?.enabled ?? true,
                        max_dimension: prev.kitty_graphics?.max_dimension ?? 4096,
                        max_payload_mb: Math.max(4, Math.min(64, prev.kitty_graphics?.max_payload_mb || 16)),
                        cache_limit_mb: prev.kitty_graphics?.cache_limit_mb ?? 256,
                        allowed_dir: prev.kitty_graphics?.allowed_dir ?? '$HOME/Pictures',
                      },
                    }));
                  }}
                />
              </div>

              <div className="form-group" style={{ margin: 0 }}>
                <label className="form-label" style={{ color: '#94a3b8', fontSize: '11px', display: 'flex', justifyContent: 'space-between' }}>
                  <span>{t.settings.kittyCacheLimitLabel}</span>
                  <span style={{ color: 'var(--accent-blue)', fontWeight: 600 }}>{formData.kitty_graphics?.cache_limit_mb ?? 256}MB</span>
                </label>
                <input
                  type="number"
                  id="input-kitty-cache-limit"
                  style={inputStyle}
                  min={64}
                  max={1024}
                  step={64}
                  value={formData.kitty_graphics?.cache_limit_mb || ''}
                  onChange={(e) => {
                    const val = parseInt(e.target.value, 10);
                    setFormData((prev) => ({
                      ...prev,
                      kitty_graphics: {
                        enabled: prev.kitty_graphics?.enabled ?? true,
                        max_dimension: prev.kitty_graphics?.max_dimension ?? 4096,
                        max_payload_mb: prev.kitty_graphics?.max_payload_mb ?? 16,
                        cache_limit_mb: isNaN(val) ? 0 : val,
                        allowed_dir: prev.kitty_graphics?.allowed_dir ?? '$HOME/Pictures',
                      },
                    }));
                  }}
                  onBlur={() => {
                    setFormData((prev) => ({
                      ...prev,
                      kitty_graphics: {
                        enabled: prev.kitty_graphics?.enabled ?? true,
                        max_dimension: prev.kitty_graphics?.max_dimension ?? 4096,
                        max_payload_mb: prev.kitty_graphics?.max_payload_mb ?? 16,
                        cache_limit_mb: Math.max(64, Math.min(1024, prev.kitty_graphics?.cache_limit_mb || 256)),
                        allowed_dir: prev.kitty_graphics?.allowed_dir ?? '$HOME/Pictures',
                      },
                    }));
                  }}
                />
              </div>
            </div>

            {/* Allowed Directory Sandbox */}
            <div className="form-group" style={{ marginBottom: '8px' }}>
              <label className="form-label" style={{ color: '#94a3b8' }}>
                {t.settings.kittyAllowedDirLabel}
              </label>
              <div style={{ display: 'flex', gap: '8px' }}>
                <input
                  type="text"
                  id="input-kitty-allowed-dir"
                  style={inputStyle}
                  placeholder="$HOME/Pictures"
                  value={formData.kitty_graphics?.allowed_dir ?? '$HOME/Pictures'}
                  onChange={(e) => {
                    const val = e.target.value;
                    setFormData((prev) => ({
                      ...prev,
                      kitty_graphics: {
                        enabled: prev.kitty_graphics?.enabled ?? true,
                        max_dimension: prev.kitty_graphics?.max_dimension ?? 4096,
                        max_payload_mb: prev.kitty_graphics?.max_payload_mb ?? 16,
                        cache_limit_mb: prev.kitty_graphics?.cache_limit_mb ?? 256,
                        allowed_dir: val,
                      },
                    }));
                  }}
                />
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ padding: '6px 10px', fontSize: '11px', whiteSpace: 'nowrap', background: '#1b2234', color: '#f8fafc' }}
                  onClick={() =>
                    setFormData((prev) => ({
                      ...prev,
                      kitty_graphics: {
                        enabled: prev.kitty_graphics?.enabled ?? true,
                        max_dimension: prev.kitty_graphics?.max_dimension ?? 4096,
                        max_payload_mb: prev.kitty_graphics?.max_payload_mb ?? 16,
                        cache_limit_mb: prev.kitty_graphics?.cache_limit_mb ?? 256,
                        allowed_dir: '$HOME/Pictures',
                      },
                    }))
                  }
                >
                  {t.common.clear || 'Reset'}
                </button>
              </div>
              <div style={{ fontSize: '11px', color: '#64748b', marginTop: '4px' }}>
                {t.settings.kittyAllowedDirDesc}
              </div>

              {/* Safety Warning for dangerous system paths */}
              {((dir: string) => {
                const trimmed = dir.trim();
                const isDangerous =
                  trimmed === '/' ||
                  trimmed === '/etc' ||
                  trimmed === '/usr' ||
                  trimmed === '/bin' ||
                  trimmed === '/sbin' ||
                  trimmed === '/lib' ||
                  trimmed === '/dev' ||
                  trimmed === '/proc' ||
                  trimmed === '/sys' ||
                  trimmed.includes('.ssh');
                return isDangerous;
              })(formData.kitty_graphics?.allowed_dir ?? '') && (
                <div
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: '6px',
                    marginTop: '8px',
                    padding: '6px 10px',
                    background: 'rgba(239, 68, 68, 0.15)',
                    border: '1px solid rgba(239, 68, 68, 0.3)',
                    borderRadius: '6px',
                    fontSize: '11px',
                    color: '#f87171',
                  }}
                >
                  <AlertTriangle size={14} style={{ flexShrink: 0 }} />
                  <span>{t.settings.kittyAllowedDirWarning}</span>
                </div>
              )}
            </div>
          </div>

          {/* Editor Settings Section */}
          <div className="settings-section">
            <div className="section-title">
              <FileCode size={14} style={{ display: 'inline', marginRight: 6, color: '#38bdf8' }} />
              {t.settings.editorSectionTitle}
            </div>

            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', padding: '12px 0' }}>
              <div style={{ paddingRight: '16px' }}>
                <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px' }}>
                  {t.settings.editorAutosaveLabel}
                </div>
                <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                  {t.settings.editorAutosaveDesc}
                </div>
              </div>
              <label className="toggle-switch" style={{ position: 'relative', display: 'inline-block', width: '44px', height: '24px', flexShrink: 0 }}>
                <input
                  type="checkbox"
                  id="toggle-editor-autosave"
                  checked={formData.editor?.autosave ?? true}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setFormData((prev) => ({
                      ...prev,
                      editor: {
                        ...prev.editor,
                        autosave: checked,
                      },
                    }));
                  }}
                  style={{ opacity: 0, width: 0, height: 0 }}
                />
                <span style={{
                  position: 'absolute',
                  cursor: 'pointer',
                  top: 0, left: 0, right: 0, bottom: 0,
                  backgroundColor: (formData.editor?.autosave ?? true) ? 'var(--accent)' : 'rgba(255, 255, 255, 0.2)',
                  borderRadius: '24px',
                  transition: '0.2s',
                }}>
                  <span style={{
                    position: 'absolute',
                    height: '18px',
                    width: '18px',
                    left: (formData.editor?.autosave ?? true) ? '23px' : '3px',
                    bottom: '3px',
                    backgroundColor: '#fff',
                    borderRadius: '50%',
                    transition: '0.2s',
                  }} />
                </span>
              </label>
            </div>
          </div>

          {/* Command History Retention Section */}
          <div className="settings-section">
            <div className="section-title">
              <HardDrive size={14} style={{ display: 'inline', marginRight: 6, color: '#38bdf8' }} />
              {t.settings.historySectionTitle}
            </div>

            <div className="form-group">
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                <label className="form-label" style={{ color: '#94a3b8' }}>
                  {t.settings.historyRetentionLabel}
                </label>
                <span style={{ color: 'var(--accent-blue)', fontWeight: 600 }}>
                  {formData.history?.retention_days ?? 30}d
                </span>
              </div>
              <input
                type="number"
                className="form-input"
                style={inputStyle}
                min={7}
                max={90}
                value={formData.history?.retention_days ?? 30}
                onChange={(e) => {
                  const val = Number.parseInt(e.target.value, 10);
                  setFormData((prev) => ({
                    ...prev,
                    history: {
                      retention_days: Number.isFinite(val) ? val : 30,
                      max_size_mb: prev.history?.max_size_mb ?? 50,
                      max_records: prev.history?.max_records ?? 10000,
                    },
                  }));
                }}
                onBlur={() => {
                  const clamped = Math.max(7, Math.min(90, Math.round(formData.history?.retention_days ?? 30)));
                  setFormData((prev) => ({
                    ...prev,
                    history: {
                      retention_days: clamped,
                      max_size_mb: prev.history?.max_size_mb ?? 50,
                      max_records: prev.history?.max_records ?? 10000,
                    },
                  }));
                }}
              />
              <div style={{ fontSize: '12px', color: '#94a3b8', marginTop: '6px', lineHeight: 1.5 }}>
                {t.settings.historyRetentionDesc}
                <br />
                {t.settings.historyLimitsInfo}
              </div>
            </div>
          </div>

          {/* About / Licenses Section */}
          <div className="settings-section" id="settings-about-licenses-section">
            <div className="section-title">
              <Info size={14} style={{ display: 'inline', marginRight: 6, color: '#38bdf8' }} />
              {t.settings.aboutSectionTitle}
            </div>

            {/* About Waddle Hero Card */}
            <div
              style={{
                padding: '14px 16px',
                background: 'linear-gradient(135deg, rgba(56, 189, 248, 0.08), rgba(99, 102, 241, 0.05))',
                border: '1px solid rgba(56, 189, 248, 0.25)',
                borderRadius: '8px',
                display: 'flex',
                flexDirection: 'column',
                gap: '8px',
              }}
            >
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', flexWrap: 'wrap', gap: '8px' }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: '12px' }}>
                  <div
                    style={{
                      width: '40px',
                      height: '40px',
                      borderRadius: '8px',
                      background: 'rgba(255, 255, 255, 0.05)',
                      border: '1px solid rgba(56, 189, 248, 0.3)',
                      boxShadow: '0 2px 8px rgba(0, 0, 0, 0.3), 0 0 10px rgba(56, 189, 248, 0.15)',
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'center',
                      flexShrink: 0,
                    }}
                  >
                    <img
                      src="/waddle-icon.svg"
                      alt="Waddle"
                      style={{
                        width: '28px',
                        height: '28px',
                        borderRadius: '4px',
                        objectFit: 'contain',
                        filter: 'drop-shadow(0 0 6px var(--accent-glow))',
                      }}
                    />
                  </div>
                  <div>
                    <div style={{ display: 'flex', alignItems: 'center', gap: '10px' }}>
                      <span style={{ fontSize: '16px', fontWeight: 700, color: '#f8fafc', letterSpacing: '0.5px' }}>
                        {t.settings.aboutAppName}
                      </span>
                      <span
                        style={{
                          fontSize: '11px',
                          background: 'rgba(56, 189, 248, 0.15)',
                          border: '1px solid rgba(56, 189, 248, 0.3)',
                          color: '#38bdf8',
                          padding: '2px 8px',
                          borderRadius: '12px',
                          fontWeight: 600,
                        }}
                      >
                        {buildInfo ? `v${buildInfo.version} · MIT License` : 'MIT License'}
                      </span>
                    </div>
                    <div style={{ fontSize: '12px', fontWeight: 500, color: '#a5b4fc', marginTop: '2px' }}>
                      {t.settings.aboutTagline}
                    </div>
                    {buildInfo && (
                      <div
                        data-testid="settings-build-info-about"
                        style={{ fontSize: '12px', color: '#94a3b8', marginTop: '2px' }}
                      >
                        {formatBuildInfoFull(buildInfo)}
                      </div>
                    )}
                  </div>
                </div>
              </div>
              <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.6 }}>
                {t.settings.aboutDescription}
              </div>
              <div style={{ fontSize: '12px', color: '#cbd5e1', lineHeight: 1.5 }}>
                {t.settings.aboutWaddleLicense}
              </div>
            </div>

            {/* Acknowledgements Sub-section */}
            <div style={{ marginTop: '6px' }}>
              <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px', display: 'flex', alignItems: 'center', gap: '6px' }}>
                <Heart size={13} style={{ color: '#f43f5e' }} />
                <span>{t.settings.acknowledgementsTitle}</span>
              </div>
              <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5, marginBottom: '10px' }}>
                {t.settings.acknowledgementsIntro}
              </div>

              {/* Project Cards Grid */}
              <div
                style={{
                  display: 'grid',
                  gridTemplateColumns: 'repeat(auto-fit, minmax(260px, 1fr))',
                  gap: '8px',
                }}
              >
                {ACKNOWLEDGED_PROJECTS.map((project) => (
                  <div
                    key={project.name}
                    id={`card-acknowledgement-${project.name.toLowerCase().replace(/[^a-z0-9]/g, '-')}`}
                    style={{
                      padding: '10px 12px',
                      background: 'rgba(255, 255, 255, 0.02)',
                      border: '1px solid rgba(255, 255, 255, 0.06)',
                      borderRadius: '6px',
                      display: 'flex',
                      flexDirection: 'column',
                      justifyContent: 'space-between',
                      gap: '6px',
                    }}
                  >
                    <div>
                      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: '4px' }}>
                        <span style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc' }}>
                          {project.name}
                        </span>
                        <span
                          style={{
                            fontSize: '10px',
                            background: 'rgba(255, 255, 255, 0.06)',
                            color: '#cbd5e1',
                            padding: '1px 6px',
                            borderRadius: '4px',
                          }}
                        >
                          {project.license}
                        </span>
                      </div>
                      <div style={{ fontSize: '11px', color: '#94a3b8', lineHeight: 1.4 }}>
                        {t.settings[project.descKey]}
                      </div>
                    </div>
                    <div style={{ display: 'flex', justifyContent: 'flex-end', marginTop: '2px' }}>
                      <button
                        type="button"
                        id={`btn-oss-${project.name.toLowerCase().replace(/[^a-z0-9]/g, '-')}`}
                        onClick={() => handleOpenExternalUrl(project.url)}
                        style={{
                          display: 'inline-flex',
                          alignItems: 'center',
                          gap: '4px',
                          background: 'transparent',
                          border: 'none',
                          color: '#38bdf8',
                          fontSize: '11px',
                          cursor: 'pointer',
                          padding: '2px 4px',
                          borderRadius: '4px',
                        }}
                        title={project.url}
                      >
                        <span>{project.url.replace(/^https?:\/\//, '').replace(/\/$/, '')}</span>
                        <ExternalLink size={11} />
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            </div>

            {/* Licenses & Third-Party Notice Sub-section */}
            <div style={{ marginTop: '8px' }}>
              <div style={{ fontSize: '13px', fontWeight: 600, color: '#f8fafc', marginBottom: '4px', display: 'flex', alignItems: 'center', gap: '6px' }}>
                <Scale size={13} style={{ color: '#38bdf8' }} />
                <span>{t.settings.licensesSectionTitle}</span>
              </div>

              <div
                style={{
                  padding: '12px 14px',
                  background: 'rgba(255, 255, 255, 0.02)',
                  border: '1px solid rgba(255, 255, 255, 0.06)',
                  borderRadius: '8px',
                  display: 'flex',
                  flexDirection: 'column',
                  gap: '10px',
                }}
              >
                <div>
                  <div style={{ fontSize: '12px', fontWeight: 600, color: '#e2e8f0', marginBottom: '3px' }}>
                    Waddle (MIT License)
                  </div>
                  <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                    {t.settings.licensesWaddleDesc}
                  </div>
                </div>

                <div style={{ borderTop: '1px solid rgba(255, 255, 255, 0.04)', paddingTop: '8px' }}>
                  <div style={{ fontSize: '12px', fontWeight: 600, color: '#e2e8f0', marginBottom: '3px' }}>
                    Third-Party Dependencies & Compliance
                  </div>
                  <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                    {t.settings.licensesThirdPartyDesc}
                  </div>
                </div>

                <div style={{ borderTop: '1px solid rgba(255, 255, 255, 0.04)', paddingTop: '8px' }}>
                  <div style={{ fontSize: '12px', fontWeight: 600, color: '#e2e8f0', marginBottom: '3px' }}>
                    {t.settings.fontsPolicyTitle}
                  </div>
                  <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5, marginBottom: '4px' }}>
                    {t.settings.fontsPolicyDesc}
                  </div>
                  <div style={{ fontSize: '12px', color: '#94a3b8', lineHeight: 1.5 }}>
                    {t.settings.assetsPolicyDesc}
                  </div>
                </div>

                <div
                  style={{
                    borderTop: '1px solid rgba(255, 255, 255, 0.04)',
                    paddingTop: '8px',
                    display: 'flex',
                    flexDirection: 'column',
                    gap: '8px',
                  }}
                >
                  <div style={{ fontSize: '11px', color: '#64748b', fontStyle: 'italic', lineHeight: 1.4 }}>
                    {t.settings.licensesAuthoritativeDesc}
                  </div>

                  <div style={{ display: 'flex', gap: '8px', flexWrap: 'wrap' }}>
                    <button
                      type="button"
                      id="btn-view-licenses-doc"
                      onClick={() =>
                        handleOpenExternalUrl(
                          selectedLang === 'ja'
                            ? 'https://github.com/wammed/Waddle/blob/main/LICENSES.ja.md'
                            : 'https://github.com/wammed/Waddle/blob/main/LICENSES.md'
                        )
                      }
                      style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        gap: '6px',
                        padding: '6px 12px',
                        fontSize: '12px',
                        background: 'rgba(56, 189, 248, 0.1)',
                        border: '1px solid rgba(56, 189, 248, 0.3)',
                        color: '#38bdf8',
                        cursor: 'pointer',
                        borderRadius: '6px',
                        fontWeight: 500,
                      }}
                    >
                      <Scale size={13} />
                      <span>{t.settings.viewLicensesDocBtn}</span>
                      <ExternalLink size={11} />
                    </button>

                    <button
                      type="button"
                      id="btn-view-license-file"
                      onClick={() => handleOpenExternalUrl('https://github.com/wammed/Waddle/blob/main/LICENSE')}
                      style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        gap: '6px',
                        padding: '6px 12px',
                        fontSize: '12px',
                        background: 'rgba(255, 255, 255, 0.04)',
                        border: '1px solid rgba(255, 255, 255, 0.12)',
                        color: '#f8fafc',
                        cursor: 'pointer',
                        borderRadius: '6px',
                        fontWeight: 500,
                      }}
                    >
                      <span>{t.settings.viewLicenseFileBtn}</span>
                      <ExternalLink size={11} />
                    </button>

                    <button
                      type="button"
                      id="btn-view-github-repo"
                      onClick={() => handleOpenExternalUrl('https://github.com/wammed/Waddle')}
                      style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        gap: '6px',
                        padding: '6px 12px',
                        fontSize: '12px',
                        background: 'rgba(255, 255, 255, 0.04)',
                        border: '1px solid rgba(255, 255, 255, 0.12)',
                        color: '#f8fafc',
                        cursor: 'pointer',
                        borderRadius: '6px',
                        fontWeight: 500,
                      }}
                    >
                      <span>{t.settings.viewRepoBtn}</span>
                      <ExternalLink size={11} />
                    </button>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>

        <div className="modal-footer" style={{ borderTop: '1px solid rgba(255,255,255,0.08)' }}>
          <span
            data-testid="settings-build-info-footer"
            style={{ fontSize: '11px', color: '#64748b' }}
          >
            {buildInfo ? formatBuildInfoShort(buildInfo) : ''}
          </span>
          <div className="modal-actions">
            <button className="btn-secondary" style={{ background: '#1b2234', color: '#f8fafc' }} onClick={onClose}>
              {t.settings.cancelBtn}
            </button>
            <button id="btn-save-settings" className="btn-primary" onClick={handleSave}>
              {savedSuccess ? <Check size={14} /> : <Save size={14} />}
              <span>{savedSuccess ? t.settings.savedBtn : t.settings.saveBtn}</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};
