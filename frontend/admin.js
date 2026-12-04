(function (window, document) {
  'use strict';

  var MODULE_ID = 'usdfan-pc-page-ad-center';
  var bound = false;
  var busy = false;
  var latestInfo = null;

  function esc(v) {
    return LS.utils.escapeHtml(v == null ? '' : String(v));
  }

  function callModuleAction(action, extra) {
    var payload = Object.assign({ module: MODULE_ID, action: action }, extra || {});
    var url = (window.AdminX && typeof AdminX.apiUrl === 'function')
      ? AdminX.apiUrl('Module/Action')
      : '/admin/api/Module/Action';
    return Promise.resolve(LS.request(url, payload, { api_type: 'full' })).then(function (res) {
      if (!res || res.code !== 1) {
        throw new Error((res && res.msg) || '请求失败');
      }
      return res.data;
    });
  }

  function base64ToFile(b64, fileName) {
    var bin = window.atob(b64);
    var bytes = new Uint8Array(bin.length);
    for (var i = 0; i < bin.length; i++) {
      bytes[i] = bin.charCodeAt(i);
    }
    return new File([bytes], fileName, { type: 'application/octet-stream' });
  }

  function uploadLsmodToHost(file, onProgress) {
    return new Promise(function (resolve, reject) {
      var form = new FormData();
      form.append('module_file', file);

      var xhr = new XMLHttpRequest();
      var url = (window.AdminX && typeof AdminX.apiUrl === 'function')
        ? AdminX.apiUrl('Module/Upload')
        : '/admin/api/Module/Upload';
      xhr.open('POST', url);
      if (window.LS && LS.i18n && typeof LS.i18n.setHeaders === 'function') {
        LS.i18n.setHeaders(xhr);
      }
      xhr.timeout = 180000;
      xhr.upload.addEventListener('progress', function (e) {
        if (e.lengthComputable && typeof onProgress === 'function') {
          onProgress(Math.round((e.loaded / e.total) * 100));
        }
      });
      xhr.onerror = function () { reject(new Error('模块安装请求网络异常')); };
      xhr.ontimeout = function () { reject(new Error('模块安装超时，请刷新页面确认版本')); };
      xhr.onload = function () {
        var res = null;
        try { res = JSON.parse(xhr.responseText); } catch (_) { res = null; }
        if (xhr.status < 200 || xhr.status >= 300 || !res || res.code !== 1) {
          reject(new Error((res && res.msg) || ('模块安装失败 (HTTP ' + xhr.status + ')')));
          return;
        }
        resolve(res);
      };
      xhr.send(form);
    });
  }

  function renderUpdateBox(info, errMsg) {
    var box = document.querySelector('#usdfan_admin_page [data-uad-update-box]');
    if (!box) return;
    if (errMsg) {
      box.innerHTML = '<span style="color:var(--ls-danger,#dc2626)">' + esc(errMsg) + '</span>';
      return;
    }
    if (!info) {
      box.innerHTML = '<span class="usdfan-admin-muted">正在检查 GitHub 最新版本…</span>';
      return;
    }

    var verBadge = document.querySelector('#usdfan_admin_page [data-uad-curver]');
    if (verBadge && info.current_version) {
      verBadge.textContent = 'v' + info.current_version;
    }

    if (!info.has_update) {
      box.innerHTML =
        '<div class="usdfan-admin-update-row">' +
        '<span>当前已是最新版本 <strong>v' + esc(info.current_version) + '</strong>（GitHub 最新 Release：v' + esc(info.latest_version) + '）</span>' +
        (info.has_package
          ? '<button type="button" class="adminx-btn adminx-btn-sm adminx-btn-secondary" data-uad-action="do-update">重新覆盖安装当前版本</button>'
          : '') +
        '</div>';
      return;
    }

    box.innerHTML =
      '<div class="usdfan-admin-update-row">' +
      '<div>' +
      '<strong>发现新版本：v' + esc(info.current_version) + ' → v' + esc(info.latest_version) + '</strong>' +
      (info.published_at ? ' <span class="usdfan-admin-muted">(' + esc(info.published_at) + ')</span>' : '') +
      '</div>' +
      (info.has_package
        ? '<button type="button" class="adminx-btn adminx-btn-primary" data-uad-action="do-update"><i class="remix-icon ri-download-cloud-2-line"></i> 一键在线更新至 v' + esc(info.latest_version) + '</button>'
        : '<a class="adminx-btn adminx-btn-secondary" href="' + esc(info.html_url) + '" target="_blank" rel="noopener">前往 GitHub 查看（构建中）</a>') +
      '</div>' +
      (info.release_notes ? '<div class="usdfan-admin-notes">' + esc(info.release_notes) + '</div>' : '');
  }

  async function checkUpdate(autoRunUpgrade) {
    if (busy) return;
    renderUpdateBox(null, null);
    try {
      var info = await callModuleAction('check_update');
      latestInfo = info;
      renderUpdateBox(info, null);
      if (autoRunUpgrade && info.has_update && info.has_package) {
        await runOnlineUpgrade();
      }
    } catch (err) {
      renderUpdateBox(null, err.message || String(err));
    }
  }

  async function runOnlineUpgrade() {
    if (busy) return;
    busy = true;
    var btn = document.querySelector('#usdfan_admin_page [data-uad-action="do-update"]');
    var setStatus = function (txt) {
      if (btn) {
        btn.disabled = true;
        btn.textContent = txt;
      }
    };
    try {
      setStatus('正在从 GitHub 下载安装包…');
      var pkg = await callModuleAction('fetch_update_package');
      var file = base64ToFile(pkg.base64, pkg.file_name);
      setStatus('正在热更新并校验模块…');
      await uploadLsmodToHost(file, function (pct) {
        setStatus(pct >= 100 ? '正在解包与热重载 Wasm…' : ('正在写入模块包 ' + pct + '%…'));
      });
      LS.ui.toast.success('竞价广告中心已在线更新至 v' + pkg.version);
      busy = false;
      await checkUpdate(false);
    } catch (err) {
      busy = false;
      LS.ui.toast.error(err.message || String(err));
      renderUpdateBox(latestInfo, null);
    }
  }

  function bindOnce() {
    if (bound) return;
    bound = true;
    document.addEventListener('click', function (ev) {
      var el = ev.target.closest('#usdfan_admin_page [data-uad-action]');
      if (!el || el.disabled) return;
      var act = el.getAttribute('data-uad-action');
      if (act === 'check-update') {
        checkUpdate(false);
      } else if (act === 'do-update') {
        var targetVer = (latestInfo && latestInfo.latest_version) || '';
        LS.ui.dialog.confirm(
          '确认在线更新',
          '将直接从 GitHub Releases 拉取 v' + esc(targetVer) + ' 安装包并在线热更新（现有广告数据、配置与流水完整保留），确认继续吗？',
          function () { runOnlineUpgrade(); }
        );
      }
    });
  }

  if (window.AdminX && typeof AdminX.registerModulePage === 'function') {
    AdminX.registerModulePage(MODULE_ID, {
      init: function () {
        bindOnce();
        var params = (AdminX.parseHash && AdminX.parseHash().params) || {};
        checkUpdate(params.autoupdate === '1');
      },
      reset: function () {
        busy = false;
      }
    });
  }
})(window, document);
