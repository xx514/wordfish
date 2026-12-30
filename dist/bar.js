/**
 * 底部答题条：背诵与默写共用同一风格，隐藏在屏幕底部。
 * 仅默写模式且答题窗口激活时启用 #answer 输入框；背诵无输入框、无发音。
 */
(function () {
  const { invoke, listen } = window.__TAURI__.core || window.__TAURI__;
  const apiEvent = window.__TAURI__.event || window.__TAURI__;

  const $ = (id) => document.getElementById(id);
  const barEl = $('bar');
  const dictateView = $('dictateView');
  const reciteView = $('reciteView');
  const reciteDoneView = $('reciteDoneView');
  const questionEl = $('question');
  const questionSubEl = $('questionSub');
  const stateBadgeEl = $('stateBadge');
  const inputEl = $('answer');
  const feedbackEl = $('feedback');
  const hintEl = $('hint');
  const reciteQuestionEl = $('reciteQuestion');
  const reciteAnswerEl = $('reciteAnswer');
  const recitePhoneticEl = $('recitePhonetic');
  const reciteNoteEl = $('reciteNote');
  const reciteProgressEl = $('reciteProgress');
  const recitePrevBtn = $('recitePrev');
  const reciteNextBtn = $('reciteNext');
  const countdownEl = $('countdown');
  const countdownBarEl = $('countdownBar');

  const COUNTDOWN_MS = 2000;
  let config = { opacity: 0.94 };
  let session = null;
  let currentWord = null;
  let activated = false;
  let submitting = false;
  let awaitingNext = false;
  let lastCorrect = true;
  let countdownTimer = null;
  let countdownRaf = null;
  let reciteWords = [];
  let reciteIndex = 0;

  function clearCountdown() {
    if (countdownTimer) { clearTimeout(countdownTimer); countdownTimer = null; }
    if (countdownRaf) { cancelAnimationFrame(countdownRaf); countdownRaf = null; }
    countdownEl.hidden = true;
    countdownEl.classList.remove('is-error');
    countdownBarEl.style.animation = 'none';
  }

  function setView(name) {
    dictateView.hidden = name !== 'dictate';
    reciteView.hidden = name !== 'recite';
    reciteDoneView.hidden = name !== 'done';
  }

  function setActiveState(isActive) {
    activated = isActive;
    inputEl.disabled = !(isActive && session && session.kind === 'dictate' && Boolean(currentWord));
    if (isActive) {
      if (session && session.kind === 'recite' && !reciteView.hidden) {
        barEl.focus();
      } else if (currentWord) {
        inputEl.focus();
        requestAnimationFrame(() => inputEl.focus());
      }
    }
  }

  function renderFeedback(html) {
    feedbackEl.innerHTML = html || '';
  }

  function setBarState(state) {
    barEl.classList.remove('state-ok', 'state-error');
    stateBadgeEl.className = 'state-badge';
    if (state === 'ok') {
      barEl.classList.add('state-ok');
      stateBadgeEl.classList.add('ok');
      stateBadgeEl.textContent = '已掌握';
    } else if (state === 'error') {
      barEl.classList.add('state-error');
      stateBadgeEl.classList.add('error');
      stateBadgeEl.textContent = '错题';
    } else {
      stateBadgeEl.textContent = '等待输入';
    }
  }

  function renderQuestionMeta(word) {
    if (!word) {
      questionSubEl.textContent = '';
      return;
    }
    const parts = [];
    if (word.phonetic) parts.push(`/${word.phonetic}/`);
    if (word.groupName) parts.push(word.groupName);
    if (session) parts.push(`${session.answered + 1}/${session.total}`);
    questionSubEl.innerHTML = parts
      .map((p, i) => (i === 0 && word.phonetic ? `<span class="ph">${escapeHtml(p)}</span>` : escapeHtml(p)))
      .join(' · ');
  }

  function escapeHtml(s) {
    return String(s)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }

  function updateHint() {
    hintEl.textContent = currentWord ? 'Enter 提交' : '请使用练习页配置';
  }

  async function loadConfig() {
    try {
      config = await invoke('get_config');
      applyOpacity(config.opacity);
    } catch (e) {
      console.error('读取配置失败', e);
    }
  }

  function applyOpacity(value) {
    const n = Number(value);
    if (Number.isFinite(n)) {
      document.documentElement.style.setProperty('--bar-opacity', String(Math.min(1, Math.max(0.25, n))));
    }
  }

  apiEvent.listen('bar-opacity', (event) => applyOpacity(event.payload));

  async function refreshSession() {
    try {
      session = await invoke('get_session_status');
    } catch (e) {
      session = null;
    }
    return session;
  }

  async function loadSession() {
    clearCountdown();
    awaitingNext = false;
    inputEl.readOnly = false;
    renderFeedback('');
    currentWord = null;
    inputEl.value = '';
    const s = await refreshSession();
    if (!s || !s.active) {
      setView('dictate');
      setBarState('idle');
      questionEl.textContent = '暂无进行中的练习';
      renderQuestionMeta(null);
      hintEl.textContent = '请使用练习页配置';
      inputEl.disabled = true;
      return;
    }
    if (s.kind === 'recite') {
      await loadRecite(s);
    } else {
      setView('dictate');
      await loadNextQuestion();
    }
  }

  // ---- 背诵：仅浏览记忆，无输入、无发音 ----
  async function loadRecite(s) {
    try {
      reciteWords = (await invoke('get_session_words')) || [];
    } catch (e) {
      reciteWords = [];
    }
    if (s.finished) {
      setView('done');
      inputEl.disabled = true;
      return;
    }
    setView('recite');
    inputEl.disabled = true;
    reciteIndex = Math.min(s.answered, Math.max(0, reciteWords.length - 1));
    renderRecite();
  }

  function renderRecite() {
    const w = reciteWords[reciteIndex];
    if (!w) return;
    reciteAnswerEl.textContent = w.answer;
    reciteAnswerEl.title = w.answer;
    recitePhoneticEl.textContent = w.phonetic ? `/${w.phonetic}/` : '';
    recitePhoneticEl.hidden = !w.phonetic;
    reciteQuestionEl.textContent = w.question;
    reciteQuestionEl.title = w.question;
    reciteNoteEl.textContent = w.note || '';
    reciteNoteEl.hidden = !w.note;
    reciteProgressEl.textContent = `${reciteIndex + 1} / ${reciteWords.length}`;
    recitePrevBtn.disabled = reciteIndex <= 0;
    reciteNextBtn.textContent = reciteIndex >= reciteWords.length - 1 ? '完成背诵' : '下一个';
  }

  async function syncReciteIndex(index) {
    try {
      session = await invoke('set_recite_progress', { index });
      reciteIndex = Math.min(index, Math.max(0, reciteWords.length - 1));
      await refreshSession();
    } catch (e) {
      renderFeedback('<span class="err">同步进度失败</span>');
    }
  }

  async function recitePrev() {
    if (reciteIndex <= 0) return;
    await syncReciteIndex(reciteIndex - 1);
    renderRecite();
  }

  async function reciteNext() {
    if (!reciteWords.length) return;
    if (reciteIndex >= reciteWords.length - 1) {
      await syncReciteIndex(reciteWords.length);
      await loadRecite(session);
      setActiveState(true);
      return;
    }
    await syncReciteIndex(reciteIndex + 1);
    renderRecite();
  }

  recitePrevBtn.addEventListener('click', recitePrev);
  reciteNextBtn.addEventListener('click', reciteNext);
  $('reciteDoneLater').addEventListener('click', endPractice);
  $('reciteDoneDictate').addEventListener('click', async () => {
    try {
      await invoke('start_dictate_from_batch');
      setView('dictate');
      await loadSession();
      setActiveState(true);
    } catch (e) {
      renderFeedback(`<span class="err">${escapeHtml(String(e))}</span>`);
    }
  });
  $('barEnd').addEventListener('click', endPractice);

  async function endPractice() {
    clearCountdown();
    awaitingNext = false;
    inputEl.readOnly = false;
    try {
      await invoke('end_session');
      await invoke('hide_bar');
    } catch (e) {
      console.error('结束练习失败', e);
    }
    setActiveState(false);
  }

  // 仅背诵时响应本窗口内的翻页导航键，不监听字符输入
  barEl.addEventListener('keydown', (e) => {
    if (reciteView.hidden) return;
    if (e.key === 'ArrowLeft') { e.preventDefault(); recitePrev(); }
    else if (e.key === 'ArrowRight' || e.key === 'Enter') { e.preventDefault(); reciteNext(); }
  });

  // ---- 默写：输入答案作答，作答结果更新掌握状态 ----
  async function loadNextQuestion() {
    clearCountdown();
    awaitingNext = false;
    inputEl.readOnly = false;
    currentWord = null;
    inputEl.value = '';
    renderFeedback('');
    try {
      const s = await refreshSession();
      if (!s || !s.active || s.kind !== 'dictate') {
        setBarState('idle');
        questionEl.textContent = '暂无可答题目';
        renderQuestionMeta(null);
        hintEl.textContent = '请使用练习页配置';
        inputEl.disabled = true;
        return;
      }
      const word = await invoke('next_session_question');
      currentWord = word;
      if (!word) {
        setBarState('idle');
        questionEl.textContent = '暂无可答题目';
        renderQuestionMeta(null);
        hintEl.textContent = '请使用练习页配置';
        inputEl.disabled = true;
        return;
      }
      setBarState('idle');
      questionEl.textContent = word.question;
      questionEl.title = word.groupName ? `${word.question}（${word.groupName}）` : word.question;
      renderQuestionMeta(word);
      inputEl.disabled = !activated;
      updateHint();
      if (activated) inputEl.focus();
    } catch (e) {
      questionEl.textContent = '加载失败';
      renderFeedback('<span class="err">加载题目失败</span>');
      inputEl.disabled = true;
    }
  }

  async function activate() {
    if (!currentWord) await loadNextQuestion();
    if (!currentWord) return;
    await invoke('activate_bar');
  }

  function startCountdown() {
    clearCountdown();
    countdownEl.classList.toggle('is-error', !lastCorrect);
    countdownEl.hidden = false;
    // 重启收缩动画
    void countdownBarEl.offsetWidth;
    countdownBarEl.style.animation = `countdown-drain ${COUNTDOWN_MS}ms linear forwards`;
    const start = performance.now();
    const tick = () => {
      if (!awaitingNext) return;
      const left = Math.max(0, COUNTDOWN_MS - (performance.now() - start));
      hintEl.textContent = `Enter 下一题 · ${(left / 1000).toFixed(1)}s`;
      if (left > 0) countdownRaf = requestAnimationFrame(tick);
    };
    tick();
    countdownTimer = setTimeout(() => goNextQuestion(), COUNTDOWN_MS);
  }

  function goNextQuestion() {
    clearCountdown();
    awaitingNext = false;
    inputEl.readOnly = false;
    loadNextQuestion().then(() => setActiveState(true));
  }

  async function submit() {
    if (!activated || submitting || !currentWord) return;
    // 展示作答结果期间再次回车，立即进入下一题
    if (awaitingNext) {
      goNextQuestion();
      return;
    }
    const value = inputEl.value;
    if (!value.trim()) {
      renderFeedback('<span class="note">请输入答案后再按 Enter</span>');
      inputEl.focus();
      return;
    }
    submitting = true;
    inputEl.disabled = true;
    try {
      const result = await invoke('submit_answer', {
        wordId: currentWord.id,
        input: value,
      });
      if (result.session) session = result.session;
      lastCorrect = Boolean(result.correct);
      const ph = currentWord.phonetic
        ? ` <span class="ph">/${escapeHtml(currentWord.phonetic)}/</span>`
        : '';
      const ans = result.standard_answer
        ? ` <span class="ans">答案：${escapeHtml(result.standard_answer)}${ph}</span>`
        : '';
      renderFeedback(lastCorrect ? `<span class="ok">✓ 正确</span>${ans}` : `<span class="err">✗ 错误</span>${ans}`);
      setBarState(lastCorrect ? 'ok' : 'error');
      awaitingNext = true;
      inputEl.disabled = false;
      inputEl.readOnly = true;
      inputEl.focus();
      startCountdown();
    } catch (e) {
      renderFeedback(`<span class="err">提交失败：${escapeHtml(String(e))}</span>`);
      inputEl.disabled = false;
      inputEl.focus();
    } finally {
      submitting = false;
    }
  }

  // 点击答题条任意位置（按钮除外）即激活对应模式；反馈阶段点击即下一题
  barEl.addEventListener('mousedown', (event) => {
    if (submitting) return;
    if (event.target.closest('button')) return;
    if (event.target !== inputEl) {
      event.preventDefault();
    }
    if (session && session.kind === 'recite') {
      if (!reciteView.hidden) barEl.focus();
      return;
    }
    if (awaitingNext) {
      goNextQuestion();
      return;
    }
    if (!activated) {
      activate();
    } else {
      inputEl.disabled = !Boolean(currentWord);
      inputEl.focus();
    }
  });

  // 仅输入框自身监听回车提交，不监听全局按键
  inputEl.addEventListener('input', () => renderFeedback(''));
  inputEl.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      submit();
    }
  });

  // 失焦时仅禁用输入框（避免后台误收字符），不自动收起答题条
  window.addEventListener('blur', () => {
    inputEl.disabled = true;
  });

  window.addEventListener('focus', () => {
    if (activated && !submitting && session && session.kind === 'dictate' && currentWord) {
      inputEl.disabled = false;
      inputEl.focus();
    }
  });

  async function onShow() {
    setActiveState(false);
    await loadConfig();
    await loadSession();
    setActiveState(true);
  }

  apiEvent.listen('bar-shown', onShow);
  apiEvent.listen('bar-activated', onShow);

  apiEvent.listen('bar-hidden', () => {
    clearCountdown();
    awaitingNext = false;
    inputEl.readOnly = false;
    setActiveState(false);
    setBarState('idle');
    renderFeedback('');
  });

  loadConfig().then(() => loadSession());
})();
