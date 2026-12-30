/**
 * 管理面板：练习（背诵 / 默写）、词库与 CSV 导入、统计与错题本、设置
 */
(function () {
  const { invoke } = window.__TAURI__.core || window.__TAURI__;
  const apiEvent = window.__TAURI__.event || window.__TAURI__;

  const $ = (id) => document.getElementById(id);
  const settingsMsg = $('settingsMsg');
  const dataMsg = $('dataMsg');
  let overview = { libraries: [], wordCount: 0 };
  let pendingRename = null;
  let pendingDelete = null;
  let detailLib = null;
  let detailPage = 1;
  let detailTotal = 0;
  let detailLoadToken = 0;
  let searchTimer = null;
  const DETAIL_PAGE_SIZE = 20;
  let toastTimer = null;
  let currentSession = null;
  let pendingLaunch = null;

  function showMsg(el, text, isError) {
    el.textContent = text || '';
    el.classList.toggle('error', Boolean(isError));
  }

  function toast(text) {
    if (!text) return;
    const el = $('appToast');
    el.textContent = text;
    el.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { el.hidden = true; }, 4000);
  }

  function escapeHtml(s) {
    return String(s)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }

  function libraryOptions(selected) {
    return overview.libraries
      .map((lib) => `<option value="${lib.id}" ${String(lib.id) === String(selected) ? 'selected' : ''}>${escapeHtml(lib.name)}</option>`)
      .join('');
  }

  function switchTab(name) {
    if (!$(`panel-${name}`)) name = 'start';
    try { localStorage.setItem('wf_active_tab', name); } catch (_) {}
    document.querySelectorAll('.tab').forEach((t) => t.classList.toggle('active', t.dataset.tab === name));
    document.querySelectorAll('.panel').forEach((p) => p.classList.toggle('active', p.id === `panel-${name}`));
    if (name === 'start') {
      Promise.all([refreshOverview(), refreshSessionStatus()]);
    } else if (name === 'libraries') {
      refreshOverview();
    } else if (name === 'stats') {
      refreshStats();
    } else if (name === 'settings') {
      loadConfig();
    }
  }

  $('tabs').addEventListener('click', (e) => {
    const btn = e.target.closest('.tab');
    if (btn) switchTab(btn.dataset.tab);
  });

  apiEvent.listen('manager-open-tab', (event) => switchTab(event.payload || 'start'));
  apiEvent.listen('session-changed', () => refreshSessionStatus());

  // ---- 公共数据 ----
  async function refreshOverview() {
    try {
      overview = await invoke('get_library_overview');
      $('practiceLibrary').innerHTML = libraryOptions($('practiceLibrary').value);
      const count = overview.libraries.length;
      const hasLibraries = count > 0;
      $('librariesLayout').classList.toggle('is-empty', !hasLibraries);
      $('libraryListCard').hidden = !hasLibraries;
      $('librarySummary').textContent = hasLibraries ? `共 ${count} 个词库 · ${overview.wordCount.toLocaleString()} 条词条` : '';
      $('dataManageSummary').textContent = `共 ${count} 个词库 · ${overview.wordCount.toLocaleString()} 条词条`;
      $('scopeAllCount').textContent = hasLibraries ? `${overview.wordCount.toLocaleString()} 条词条` : '全部未掌握词';
      renderLibraries();
    } catch (e) {
      toast(`读取词库失败：${e}`);
    }
  }

  // ---- 练习 ----
  function selectedScope() {
    const kind = document.querySelector('input[name="practiceScope"]:checked').value;
    return {
      kind,
      id: kind === 'library' ? Number($('practiceLibrary').value) || null : null,
    };
  }

  function selectedMode() {
    return document.querySelector('input[name="practiceMode"]:checked').value;
  }

  function updateModeUI() {
    const mode = selectedMode();
    document.querySelectorAll('.segment label').forEach((label) => {
      label.classList.toggle('on', label.querySelector('input').value === mode);
    });
    const isRecite = mode === 'recite';
    $('reciteCount').hidden = !isRecite;
    $('reciteCountLabel').hidden = !isRecite;
    $('dictateHint').hidden = isRecite;
    $('startPractice').textContent = isRecite ? '开始背诵' : '开始默写';
  }

  function updateScopeUI() {
    const kind = selectedScope().kind;
    document.querySelectorAll('.scope-card').forEach((card) => {
      card.classList.toggle('selected', card.querySelector('input').value === kind);
    });
    $('practiceLibrary').disabled = kind !== 'library';
  }

  document.querySelectorAll('input[name="practiceMode"]').forEach((r) => {
    r.addEventListener('change', updateModeUI);
  });

  document.querySelectorAll('input[name="practiceScope"]').forEach((r) => {
    r.addEventListener('change', async () => {
      updateScopeUI();
      await discardBatch();
    });
  });
  $('practiceLibrary').addEventListener('change', discardBatch);

  async function discardBatch() {
    if (currentSession && currentSession.active) {
      try {
        await invoke('end_session');
        await invoke('hide_bar');
      } catch (e) {
        toast(String(e));
      }
      await refreshSessionStatus();
    }
  }

  async function refreshSessionStatus() {
    try {
      const s = await invoke('get_session_status');
      currentSession = s;
      const badge = $('sessionStateBadge');
      badge.className = 'state-badge';
      if (!s.active) {
        badge.textContent = '未开始';
      } else if (s.paused) {
        badge.textContent = '已暂停';
      } else if (s.kind === 'recite') {
        badge.textContent = '背诵中';
        badge.classList.add('reciting');
      } else if (s.kind === 'dictate') {
        badge.textContent = '默写中';
        badge.classList.add('dictating');
      } else {
        badge.textContent = '未开始';
      }
    } catch (e) {
      toast(`读取练习状态失败：${e}`);
    }
  }

  async function launchPractice(opts) {
    const isRecite = opts.kind === 'recite';
    await invoke('start_practice', {
      scope: opts.scope,
      kind: opts.kind,
      // 默写不指定数量，由后端循环抽取直至手动结束
      count: isRecite ? Math.max(1, Math.min(1000, Number($('reciteCount').value) || 10)) : 0,
    });
    await invoke('activate_bar');
    await refreshSessionStatus();
  }

  async function requestStart() {
    const scope = selectedScope();
    if (scope.kind === 'library' && !scope.id) return toast('请先选择一个词库');
    const opts = {
      scope,
      kind: selectedMode(),
    };
    try {
      const s = await invoke('get_session_status');
      if (s.active) {
        pendingLaunch = opts;
        $('restartDesc').textContent = `当前有进行中的${s.kind === 'recite' ? '背诵' : '默写'}会话，是否结束当前会话，开启新的练习？`;
        $('restartModal').hidden = false;
        return;
      }
      await launchPractice(opts);
    } catch (e) {
      toast(String(e));
    }
  }

  $('startPractice').addEventListener('click', requestStart);
  $('restartCancel').addEventListener('click', () => {
    pendingLaunch = null;
    $('restartModal').hidden = true;
  });
  $('restartConfirm').addEventListener('click', async () => {
    const opts = pendingLaunch;
    pendingLaunch = null;
    $('restartModal').hidden = true;
    if (!opts) return;
    try {
      await invoke('end_session');
      await invoke('hide_bar');
      await launchPractice(opts);
    } catch (e) {
      toast(String(e));
    }
  });

  // ---- 词库列表 ----
  function renderLibraries() {
    $('librariesBody').innerHTML = overview.libraries
      .map((lib) => {
        const pct = Number(lib.masteryPercent) || 0;
        const created = (lib.createdAt || '—').slice(0, 16);
        return `<tr>
          <td>${escapeHtml(lib.name)}</td>
          <td class="faint" style="font-variant-numeric:tabular-nums">${lib.wordCount.toLocaleString()}</td>
          <td>
            <div class="progress-cell">
              <div class="bar-track"><div class="bar-fill" style="width:${pct}%"></div></div>
              <span>${pct}%</span>
            </div>
          </td>
          <td class="muted" style="font-variant-numeric:tabular-nums">${escapeHtml(created)}</td>
          <td class="row-actions">
            <button class="sm" data-lib-detail="${lib.id}">详情</button>
            <button class="sm ghost" data-lib-rename="${lib.id}">重命名</button>
            <button class="sm danger" data-lib-del="${lib.id}">删除</button>
          </td>
        </tr>`;
      })
      .join('');
  }

  function closeDetailModal() {
    detailLib = null;
    detailLoadToken += 1;
    clearTimeout(searchTimer);
    $('detailModal').hidden = true;
  }

  function renderDetailPagination(totalPages) {
    const total = detailTotal;
    const pages = Math.max(1, totalPages);
    $('wordPageInfo').textContent = total
      ? `第 ${detailPage} / ${pages} 页 · 共 ${total} 条（每页 ${DETAIL_PAGE_SIZE} 条）`
      : '共 0 条';
    $('wordFirstPage').disabled = detailPage <= 1;
    $('wordPrevPage').disabled = detailPage <= 1;
    $('wordNextPage').disabled = detailPage >= pages;
    $('wordLastPage').disabled = detailPage >= pages;
  }

  async function loadDetailWords() {
    if (!detailLib) return;
    const token = ++detailLoadToken;
    const memorized = $('wordMastery').value;
    const keyword = $('wordKeyword').value.trim();
    const params = {
      groupId: detailLib.id,
      memorized: memorized === 'all' ? null : memorized,
      keyword,
    };
    try {
      const [total, words] = await Promise.all([
        invoke('count_words', params),
        invoke('list_words', {
          ...params,
          limit: DETAIL_PAGE_SIZE,
          offset: (detailPage - 1) * DETAIL_PAGE_SIZE,
        }),
      ]);
      if (token !== detailLoadToken) return;
      detailTotal = Number(total) || 0;
      const totalPages = Math.max(1, Math.ceil(detailTotal / DETAIL_PAGE_SIZE));
      if (detailPage > totalPages) {
        detailPage = totalPages;
        await loadDetailWords();
        return;
      }
      const tbody = $('wordListBody');
      if (!words.length) {
        tbody.innerHTML = '<tr><td colspan="6" class="empty">暂无匹配的单词</td></tr>';
      } else {
        tbody.innerHTML = words
          .map((w) => `<tr>
            <td class="word-question" title="${escapeHtml(w.question)}"><span class="clamp">${escapeHtml(w.question)}</span></td>
            <td class="word-answer" title="${escapeHtml(w.answer)}">${escapeHtml(w.answer)}</td>
            <td class="phonetic" title="${w.phonetic ? '/' + escapeHtml(w.phonetic) + '/' : ''}">${w.phonetic ? '/' + escapeHtml(w.phonetic) + '/' : '—'}</td>
            <td class="word-note" title="${escapeHtml(w.note || '')}">${escapeHtml(w.note || '—')}</td>
            <td class="word-errors">${w.errorCount}</td>
            <td><span class="status-pill ${w.memorized ? 'memorized' : ''}">${w.memorized ? '已掌握' : '未掌握'}</span></td>
          </tr>`)
          .join('');
      }
      renderDetailPagination(totalPages);
    } catch (e) {
      toast(`读取单词列表失败：${e}`);
    }
  }

  function goDetailPage(page) {
    const totalPages = Math.max(1, Math.ceil(detailTotal / DETAIL_PAGE_SIZE));
    const next = Math.min(totalPages, Math.max(1, page));
    if (next === detailPage) return;
    detailPage = next;
    loadDetailWords();
  }

  async function openDetailModal(lib, keyword) {
    detailLib = lib;
    detailPage = 1;
    detailTotal = lib.wordCount;
    detailLoadToken += 1;
    clearTimeout(searchTimer);
    $('detailTitle').textContent = `词库「${lib.name}」· 单词列表`;
    $('detailSummary').textContent = `共 ${lib.wordCount} 条词条 · 已掌握 ${lib.masteredCount} 条（${lib.masteryPercent}%）`;
    $('wordKeyword').value = keyword || '';
    $('wordMastery').value = 'all';
    $('detailModal').hidden = false;
    await loadDetailWords();
  }

  $('detailClose').addEventListener('click', closeDetailModal);
  $('detailModal').addEventListener('click', (e) => {
    if (e.target === $('detailModal')) closeDetailModal();
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && !$('detailModal').hidden) closeDetailModal();
  });
  $('wordKeyword').addEventListener('input', () => {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      detailPage = 1;
      loadDetailWords();
    }, 180);
  });
  $('wordMastery').addEventListener('change', () => {
    detailPage = 1;
    loadDetailWords();
  });
  $('wordFirstPage').addEventListener('click', () => goDetailPage(1));
  $('wordPrevPage').addEventListener('click', () => goDetailPage(detailPage - 1));
  $('wordNextPage').addEventListener('click', () => goDetailPage(detailPage + 1));
  $('wordLastPage').addEventListener('click', () => goDetailPage(Math.max(1, Math.ceil(detailTotal / DETAIL_PAGE_SIZE))));

  function closeRenameModal() {
    pendingRename = null;
    $('renameModal').hidden = true;
  }

  $('librariesBody').addEventListener('click', (e) => {
    const detail = e.target.closest('[data-lib-detail]');
    const rename = e.target.closest('[data-lib-rename]');
    const del = e.target.closest('[data-lib-del]');
    if (detail) {
      const lib = overview.libraries.find((x) => x.id === Number(detail.dataset.libDetail));
      if (lib) openDetailModal(lib);
    } else if (rename) {
      pendingRename = overview.libraries.find((x) => x.id === Number(rename.dataset.libRename));
      if (!pendingRename) return;
      $('renameInput').value = pendingRename.name;
      $('renameModal').hidden = false;
      $('renameInput').focus();
      $('renameInput').select();
    } else if (del) {
      pendingDelete = overview.libraries.find((x) => x.id === Number(del.dataset.libDel));
      if (!pendingDelete) return;
      $('deleteTitle').textContent = `删除词库「${pendingDelete.name}」`;
      $('deleteDesc').textContent = `是否直接删除该词库以及词库内全部 ${pendingDelete.wordCount} 条单词？此操作不可撤销。`;
      $('deleteModal').hidden = false;
    }
  });

  $('renameCancel').addEventListener('click', closeRenameModal);
  $('renameConfirm').addEventListener('click', async () => {
    if (!pendingRename) return;
    const lib = pendingRename;
    const name = $('renameInput').value.trim();
    if (!name) return toast('请输入词库名称');
    closeRenameModal();
    try {
      await invoke('rename_library', { id: lib.id, name });
      await refreshOverview();
    } catch (e) {
      toast(String(e));
    }
  });
  $('renameInput').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') $('renameConfirm').click();
    if (e.key === 'Escape') closeRenameModal();
  });

  function closeDeleteModal() {
    pendingDelete = null;
    $('deleteModal').hidden = true;
  }

  $('deleteCancel').addEventListener('click', closeDeleteModal);
  $('deleteConfirm').addEventListener('click', async () => {
    if (!pendingDelete) return;
    const lib = pendingDelete;
    closeDeleteModal();
    try {
      await invoke('delete_library', { id: lib.id });
      await refreshOverview();
    } catch (e) {
      toast(String(e));
    }
  });

  // ---- CSV 导入 ----
  $('importCsv').addEventListener('click', async () => {
    const name = $('libraryName').value.trim();
    if (!name) return toast('请输入词库名称');
    try {
      await invoke('import_csv', { name });
      await refreshOverview();
    } catch (e) {
      toast(`导入失败：${String(e)}`);
    }
  });

  $('libraryName').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') $('importCsv').click();
  });

  $('sampleCsv').addEventListener('click', async () => {
    try {
      await invoke('export_sample_csv');
    } catch (e) {
      toast(String(e));
    }
  });

  async function importBuiltin(key) {
    try {
      const res = await invoke('import_builtin_library', { key });
      await refreshOverview();
      toast(`「${res.libraryName}」${res.createdLibrary ? '已创建，' : ''}新增 ${res.imported.toLocaleString()} 条词条（重复题干自动跳过）`);
    } catch (e) {
      toast(`导入失败：${String(e)}`);
    }
  }

  $('importCet4').addEventListener('click', () => importBuiltin('cet4'));
  $('importCet6').addEventListener('click', () => importBuiltin('cet6'));

  // ---- 统计 ----
  async function refreshStats() {
    try {
      const stats = await invoke('get_stats');
      const rate = stats.wordCount > 0 ? ((stats.memorizedWordCount / stats.wordCount) * 100).toFixed(1) : '0.0';
      const todayShare = stats.totalCount > 0 ? Math.round((stats.todayCount / stats.totalCount) * 100) : 0;
      $('todayCount').textContent = stats.todayCount.toLocaleString();
      $('todayShareBar').style.width = `${todayShare}%`;
      $('masteryRate').innerHTML = `${rate}%<em id="masteryRateSub">${stats.memorizedWordCount.toLocaleString()} / ${stats.wordCount.toLocaleString()}</em>`;
      $('masteryRateBar').style.width = `${rate}%`;
      $('totalCount').textContent = stats.totalCount.toLocaleString();
      $('wrongWordCount').textContent = stats.wrongWordCount.toLocaleString();
      $('memorizedWordCount').textContent = stats.memorizedWordCount.toLocaleString();
      $('dataManageSummary').textContent = `共 ${stats.libraryCount} 个词库 · ${stats.wordCount.toLocaleString()} 条词条`;
      const words = await invoke('get_wrong_words');
      const tbody = $('wrongWordsBody');
      if (!words.length) {
        tbody.innerHTML = '<tr><td colspan="6" class="empty">暂无错题</td></tr>';
      } else {
        tbody.innerHTML = words
          .map((w) => `<tr>
            <td title="${escapeHtml(w.question)}">${escapeHtml(w.question)}</td>
            <td>${escapeHtml(w.answer)}</td>
            <td class="muted">${escapeHtml(w.groupName || '—')}</td>
            <td><span class="badge ${w.errorCount >= 3 ? 'warn' : ''}">${w.errorCount}</span></td>
            <td class="muted" style="font-variant-numeric:tabular-nums">${escapeHtml((w.lastAnswerTime || '—').slice(0, 16))}</td>
            <td><div class="row-actions"><button class="sm ghost" data-wrong-detail="${w.groupId}" data-wrong-key="${escapeHtml(w.answer)}">详情</button></div></td>
          </tr>`)
          .join('');
      }
    } catch (e) {
      showMsg(dataMsg, `读取统计失败：${e}`, true);
    }
  }

  $('wrongWordsBody').addEventListener('click', (e) => {
    const btn = e.target.closest('[data-wrong-detail]');
    if (!btn) return;
    const lib = overview.libraries.find((x) => x.id === Number(btn.dataset.wrongDetail));
    if (lib) openDetailModal(lib, btn.dataset.wrongKey);
  });

  $('refreshStats').addEventListener('click', refreshStats);

  $('exportBackup').addEventListener('click', async () => {
    try {
      const ok = await invoke('export_backup');
      if (ok) showMsg(dataMsg, '备份已导出 ✓', false);
    } catch (e) { showMsg(dataMsg, String(e), true); }
  });

  $('resetRecords').addEventListener('click', async () => {
    if (!window.confirm('确定清空全部答题流水与错误次数吗？词库与词条内容会保留。建议先导出备份。')) return;
    try {
      await invoke('reset_learning_records');
      showMsg(dataMsg, '学习记录已重置，词库与词条已保留 ✓', false);
      await refreshStats();
    } catch (e) { showMsg(dataMsg, String(e), true); }
  });

  function syncHotkeyPreview() {
    $('hotkeyShowVal').textContent = $('hotkeyShow').value || '未设置';
    $('hotkeyBossVal').textContent = $('hotkeyBoss').value || '未设置';
    $('hotkeyReciteVal').textContent = $('hotkeyRecite').value || '未设置';
    $('hotkeyDictateVal').textContent = $('hotkeyDictate').value || '未设置';
    $('hotkeyPauseVal').textContent = $('hotkeyPause').value || '未设置';
  }

  // ---- 设置 ----
  async function loadConfig() {
    try {
      const cfg = await invoke('get_config');
      $('alwaysOnTop').checked = cfg.alwaysOnTop;
      $('opacity').value = cfg.opacity;
      $('opacityLabel').textContent = Number(cfg.opacity).toFixed(2);
      $('matchMode').value = cfg.matchMode;
      $('hotkeyShow').value = cfg.hotkeyShow;
      $('hotkeyBoss').value = cfg.hotkeyBoss;
      $('hotkeyRecite').value = cfg.hotkeyRecite;
      $('hotkeyDictate').value = cfg.hotkeyDictate;
      $('hotkeyPause').value = cfg.hotkeyPause;
      syncHotkeyPreview();
      await refreshDataDir();
    } catch (e) {
      showMsg(settingsMsg, `读取配置失败：${e}`, true);
    }
  }

  async function refreshDataDir() {
    try {
      const info = await invoke('get_data_dir');
      $('dataDirPath').textContent = `${info.currentDir}（${info.isCustom ? '自定义' : '默认'}）`;
      $('dataDirPath').title = `默认目录：${info.defaultDir}`;
    } catch (e) {
      $('dataDirPath').textContent = `读取失败：${e}`;
    }
  }

  $('chooseDataDir').addEventListener('click', async () => {
    try {
      const info = await invoke('choose_data_dir');
      await refreshDataDir();
      showMsg(settingsMsg, info.isCustom ? '数据目录已切换并迁移 ✓' : '已保持默认目录', false);
    } catch (e) {
      showMsg(settingsMsg, String(e), true);
    }
  });

  $('resetDataDir').addEventListener('click', async () => {
    try {
      await invoke('reset_data_dir');
      await refreshDataDir();
      showMsg(settingsMsg, '已恢复默认数据目录并迁移 ✓', false);
    } catch (e) {
      showMsg(settingsMsg, String(e), true);
    }
  });

  $('opacity').addEventListener('input', (e) => {
    $('opacityLabel').textContent = Number(e.target.value).toFixed(2);
  });

  document.querySelectorAll('.chip').forEach((chip) => {
    chip.addEventListener('click', () => {
      $('hotkeyShow').value = chip.dataset.show;
      $('hotkeyBoss').value = chip.dataset.boss;
      $('hotkeyRecite').value = chip.dataset.recite;
      $('hotkeyDictate').value = chip.dataset.dictate;
      $('hotkeyPause').value = chip.dataset.pause;
      syncHotkeyPreview();
    });
  });

  $('saveSettings').addEventListener('click', async () => {
    const patch = {
      alwaysOnTop: $('alwaysOnTop').checked,
      opacity: $('opacity').value,
      matchMode: $('matchMode').value,
      hotkeyShow: $('hotkeyShow').value.trim(),
      hotkeyBoss: $('hotkeyBoss').value.trim(),
      hotkeyRecite: $('hotkeyRecite').value.trim(),
      hotkeyDictate: $('hotkeyDictate').value.trim(),
      hotkeyPause: $('hotkeyPause').value.trim(),
    };
    try {
      await invoke('update_config', { patch });
      syncHotkeyPreview();
      showMsg(settingsMsg, '设置已保存并生效 ✓', false);
    } catch (e) {
      showMsg(settingsMsg, String(e), true);
    }
  });

  document.querySelectorAll('.about-card [data-copy]').forEach((btn) => {
    btn.addEventListener('click', async () => {
      const text = btn.dataset.copy;
      try {
        if (navigator.clipboard && navigator.clipboard.writeText) {
          await navigator.clipboard.writeText(text);
        } else {
          const ta = document.createElement('textarea');
          ta.value = text;
          ta.style.position = 'fixed';
          ta.style.opacity = '0';
          document.body.appendChild(ta);
          ta.select();
          document.execCommand('copy');
          ta.remove();
        }
        toast(`已复制：${text}`);
      } catch (_) {
        toast(`复制失败，请手动选择：${text}`);
      }
    });
  });

  // 初始化
  updateScopeUI();
  updateModeUI();
  Promise.all([loadConfig(), refreshOverview(), refreshSessionStatus()]);
  // 从托盘重新打开管理窗口时恢复上次所在页签
  let initialTab = new URLSearchParams(location.search).get('tab');
  if (!initialTab) {
    try { initialTab = localStorage.getItem('wf_active_tab'); } catch (_) {}
  }
  if (initialTab) switchTab(initialTab);
  // 通知 Rust 侧前端已就绪（事件循环已运行），完成窗体定位与聚焦
  invoke('manager_ready').catch(() => {});
})();
