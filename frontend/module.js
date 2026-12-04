(function (window, document) {
  'use strict';

  var runtime = window.module || {};
  var base = String(runtime.action_base || '');
  if (!base.includes('/usdfan-pc-page-ad-center/')) return;

  var assets = String(runtime.asset_base || '');
  var version = encodeURIComponent(runtime.version || '2.0.0');

  if (window.UsdfanAdCenterBoot) return;
  var boot = {};
  window.UsdfanAdCenterBoot = boot;

  var root = null;
  var current = null;
  var disposed = false;

  var app = {
    data: null,
    assets: assets,
    version: version
  };

  app.t = function (s, vars) {
    if (typeof window.__ === 'function') return window.__(s, vars);
    if (!vars) return s;
    return String(s).replace(/\{\$(\w+)\}/g, function (_, k) {
      return vars[k] != null ? vars[k] : '';
    });
  };

  app.esc = function (v) {
    return LS.utils.escapeHtml(v == null ? '' : String(v));
  };

  app.api = function (action, values) {
    var payload = {};
    Object.keys(values || {}).forEach(function (k) {
      var val = values[k];
      if (val === undefined || val === null) return;
      payload[k] = typeof val === 'object' ? JSON.stringify(val) : String(val);
    });
    return Promise.resolve(LS.request(base + action, payload, { api_type: 'full' })).then(function (r) {
      if (!r || r.code !== 1) {
        throw new Error((r && r.msg) || app.t('请求未完成'));
      }
      return r.data;
    });
  };

  app.toast = function (text) {
    LS.ui.toast.success(text);
  };

  app.error = function (err) {
    if (!root || !root.isConnected) return;
    var msg = (err && err.message) ? err.message : String(err || app.t('操作失败'));
    LS.ui.toast.error(msg);
  };

  app.login = function () {
    if (LS.loginDialog) LS.loginDialog.open();
  };

  app.confirm = function (title, text, fn, onCancel) {
    LS.ui.dialog.confirm(
      title,
      text,
      function () {
        Promise.resolve().then(fn).catch(app.error);
      },
      onCancel || null,
      'warning'
    );
  };

  app.modal = function (title, html, opts) {
    var options = opts || {};
    return LS.ui.modal.show({
      title: app.esc(title),
      content: '<div class="usdfan-ad-modal">' + html + '</div>',
      size: options.size || 'lg',
      closeOnOverlay: options.closeOnOverlay !== false,
      onShow: options.onShow
    });
  };

  app.decimals = function () {
    return Number((app.data && app.data.market && app.data.market.decimals) ?? 2);
  };

  app.currencyName = function () {
    return (app.data && app.data.market && app.data.market.currency_name) || '金币';
  };

  app.currencyKey = function () {
    return (app.data && app.data.market && app.data.market.currency) || 'credit';
  };

  app.money = function (amount, currencyName) {
    return app.esc(amount) + ' ' + app.esc(currencyName || app.currencyName());
  };

  app.sideLabel = function (platform) {
    return platform === 'mobile' ? app.t('移动端信息流') : app.t('PC 信息流');
  };

  app.statusLabel = function (status, pauseReason) {
    if (status === 'active') return app.t('投放中');
    if (status === 'offline') return app.t('违规下架');
    if (pauseReason === 'insufficient_balance') return app.t('余额不足暂停');
    if (pauseReason === 'period_ended') return app.t('到期未续已停');
    if (pauseReason === 'below_min_budget') return app.t('低于底价暂停');
    if (pauseReason === 'slot_disabled') return app.t('版位关闭暂停');
    return app.t('已暂停');
  };

  app.statusTone = function (status, pauseReason) {
    if (status === 'active') return 'active';
    if (status === 'offline') return 'offline';
    if (pauseReason === 'insufficient_balance' || pauseReason === 'below_min_budget') return 'warning';
    return 'paused';
  };

  app.statusCell = function (status, pauseReason) {
    var tone = app.statusTone(status, pauseReason);
    return '<span class="usdfan-ad-status usdfan-ad-status-' + tone + '">' +
      app.esc(app.statusLabel(status, pauseReason)) +
      '</span>';
  };

  // Fixed-point math matching Rust src/money.rs
  app.parseUnits = function (raw, decimals) {
    var dec = decimals != null ? decimals : app.decimals();
    var s = String(raw == null ? '' : raw).trim();
    if (!s || /^[+-]/.test(s)) return null;
    var parts = s.split('.');
    if (parts.length > 2) return null;
    var ip = parts[0] || '';
    var fp = parts.length === 2 ? parts[1] : '';
    if (!ip && !fp) return null;
    if ((ip && !/^\d+$/.test(ip)) || (fp && !/^\d+$/.test(fp))) return null;
    if (ip.length > 13) return null;
    var trimmedFp = fp.replace(/0+$/, '');
    if (trimmedFp.length > dec) return null;
    var factor = Math.pow(10, dec);
    var intVal = ip ? Number(ip) : 0;
    var paddedFp = trimmedFp;
    while (paddedFp.length < dec) paddedFp += '0';
    var fracVal = dec === 0 || !paddedFp ? 0 : Number(paddedFp);
    return Math.round(intVal * factor + fracVal);
  };

  app.formatUnits = function (units, decimals) {
    var dec = decimals != null ? decimals : app.decimals();
    var n = Math.max(0, Math.round(Number(units) || 0));
    if (dec === 0) return String(n);
    var factor = Math.pow(10, dec);
    var ip = Math.floor(n / factor);
    var fp = String(n % factor);
    while (fp.length < dec) fp = '0' + fp;
    return ip + '.' + fp;
  };

  app.calcBidUpCharge = function (oldUnits, newUnits, remSecs) {
    if (newUnits <= oldUnits) return 0;
    var clamped = Math.max(1, Math.min(86400, Math.floor(Number(remSecs) || 0)));
    var diff = newUnits - oldUnits;
    return Math.max(1, Math.ceil((diff * clamped) / 86400));
  };

  app.predictRank = function (activeBids, candidateUnits, decimals, excludeOldUnits) {
    var dec = decimals != null ? decimals : app.decimals();
    var skipped = false;
    var aheadOrEqual = 0;
    (activeBids || []).forEach(function (bStr) {
      var u = app.parseUnits(bStr, dec);
      if (u == null) return;
      if (!skipped && excludeOldUnits != null && u === excludeOldUnits) {
        skipped = true;
        return;
      }
      if (u >= candidateUnits) aheadOrEqual += 1;
    });
    return aheadOrEqual + 1;
  };

  app.formatRemain = function (secs) {
    var s = Math.max(0, Math.floor(Number(secs) || 0));
    if (s <= 0) return app.t('已到期');
    var h = Math.floor(s / 3600);
    var m = Math.floor((s % 3600) / 60);
    if (h > 0) return h + 'h ' + m + 'm';
    return Math.max(1, m) + 'm';
  };

  app.formatTime = function (unixSec) {
    if (!unixSec) return '-';
    if (LS.fmt && typeof LS.fmt.stamp === 'function') {
      return LS.fmt.stamp(Number(unixSec) * 1000);
    }
    return new Date(Number(unixSec) * 1000).toLocaleString('zh-CN');
  };

  app.pager = function (data) {
    var page = Number(data.page || 1);
    var pages = Math.max(1, Number(data.pages || 1));
    var total = Number(data.total || 0);
    return '<div class="usdfan-ad-pagination">' +
      '<span>' + app.t('共 {$total} 条', { total: total }) + '</span>' +
      '<div class="usdfan-ad-pagination-controls">' +
      '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-secondary" data-action="page" data-page="' + (page - 1) + '"' + (page <= 1 ? ' disabled' : '') + '>' + app.t('上一页') + '</button>' +
      '<span>' + page + ' / ' + pages + '</span>' +
      '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-secondary" data-action="page" data-page="' + (page + 1) + '"' + (page >= pages ? ' disabled' : '') + '>' + app.t('下一页') + '</button>' +
      '</div></div>';
  };

  app.feedPreview = function (creative, side) {
    var c = creative || {};
    var media = c.media_url;
    var title = c.title && c.title.trim() ? c.title.trim() : app.t('填写推广标题后在此实时展示');
    var copy = c.content && c.content.trim() ? c.content.trim() : app.t('补充一句清晰的推广说明，将随信息流自然呈现给目标读者。');
    var visual = media
      ? '<img src="' + app.esc(media) + '" alt="' + app.esc(title) + '">'
      : '<div class="usdfan-ad-preview-placeholder"><i class="remix-icon ri-image-line" aria-hidden="true"></i><span>' + app.t('上传配图后预览信息流卡片效果') + '</span></div>';

    return '<div class="usdfan-ad-device ' + (side === 'mobile' ? 'usdfan-ad-device-mobile' : '') + '">' +
      '<article class="usdfan-ad-feed-card">' +
      '<div class="usdfan-ad-feed-head">' +
      '<span class="usdfan-ad-feed-avatar"><i class="remix-icon ri-megaphone-line" aria-hidden="true"></i></span>' +
      '<div class="usdfan-ad-feed-author">' +
      '<strong>' + app.esc(title) + '</strong>' +
      '<small>' + app.t('赞助推广') + ' · ' + (side === 'mobile' ? app.t('移动端信息流') : app.t('PC 首页信息流')) + '</small>' +
      '</div>' +
      '</div>' +
      '<p class="usdfan-ad-feed-copy" dir="auto">' + app.esc(copy) + '</p>' +
      '<div class="usdfan-ad-feed-media">' + visual + '</div>' +
      '<div class="usdfan-ad-feed-foot">' +
      '<span class="usdfan-ad-feed-domain">' + app.esc(c.link_url || 'https://usd.fan') + '</span>' +
      '<span class="usdfan-ad-feed-cta">' + app.t('了解详情') + ' <i class="remix-icon ri-arrow-right-up-line" aria-hidden="true"></i></span>' +
      '</div>' +
      '</article>' +
      '</div>';
  };

  // Shared cloud/local image uploader
  var mediaReady = null;
  function ensureMediaAssets() {
    if (!mediaReady) {
      var cdnBase = ((window.ls && window.ls.cdn_url) || '').replace(/\/$/, '');
      mediaReady = Promise.all([
        (LS.imgPicker && LS.cloudFile)
          ? Promise.resolve()
          : new Promise(function (resolve, reject) {
              LS.utils.loadJS(cdnBase + '/pc/js/cloud-file.js', {
                id: 'usdfan-ad-cloud-file',
                onload: resolve,
                onerror: reject
              });
            }),
        new Promise(function (resolve, reject) {
          var link = LS.utils.loadCSS(cdnBase + '/pc/css/cloud-file.css', {
            onload: resolve,
            onerror: function () {
              if (link) link.remove();
              reject(new Error(app.t('云相册样式加载失败')));
            }
          });
        })
      ]).catch(function (err) {
        mediaReady = null;
        throw err;
      });
    }
    return mediaReady;
  }

  app.pickImage = function (triggerEl, onPicked) {
    if (!app.data.viewer.id) {
      app.login();
      return;
    }
    var maxMb = Number((app.data.market && app.data.market.max_image_mb) || 10);
    ensureMediaAssets()
      .then(function () {
        LS.imgPicker.pick(triggerEl, {
          api: base + 'upload_media',
          cloudField: 'md5',
          data: { file_type: 'img' },
          accept: 'image/*',
          extList: ['jpg', 'jpeg', 'png', 'gif', 'webp'],
          maxSize: maxMb,
          onSuccess: function (url, res) {
            var d = (res && res.data) || {};
            onPicked({
              media_id: d.media_id,
              url: d.url || url
            });
          },
          onError: function (msg) {
            app.error(new Error(msg));
          }
        });
      })
      .catch(function () {
        app.error(new Error(app.t('素材选择器加载失败，请刷新页面重试')));
      });
  };

  // Shared system wallet recharge helper (supports online recharge, cardkey, exchange, or overview fallback)
  app.openRecharge = async function (onClosed) {
    if (!app.data || !app.data.viewer || !app.data.viewer.id) {
      app.login();
      return;
    }
    var currency = app.currencyKey();
    try {
      var res = await LS.request('/api/pc/wallet/init');
      var wallet = (res && res.code === 1 && res.data) ? res.data : {};
      var tabs = wallet.tabs || [];
      var hasTab = function (k) { return tabs.some(function (t) { return t.key === k; }); };
      var supportsDirectRecharge = hasTab('recharge') && (wallet.recharge || []).some(function (t) { return t.key === currency; });

      if (!window.LSWallet) {
        await new Promise(function (resolve, reject) {
          LS.utils.loadJS('/pc/js/wallet.js', {
            id: 'usdfan-ad-wallet',
            onload: resolve,
            onerror: function () { reject(new Error(app.t('系统钱包组件加载失败'))); }
          });
        });
      }

      var targetTab = supportsDirectRecharge
        ? 'recharge'
        : (hasTab('cardkey') ? 'cardkey' : (hasTab('exchange') ? 'exchange' : 'overview'));
      var openOpts = supportsDirectRecharge ? { rechargeCurrencyKey: currency } : {};

      var seen = false;
      var obs = new MutationObserver(function () {
        var modalNode = document.getElementById('ls-wallet-modal') || document.querySelector('.lsw');
        if (modalNode) {
          seen = true;
        } else if (seen) {
          obs.disconnect();
          if (typeof onClosed === 'function') onClosed();
        }
      });
      obs.observe(document.body, { childList: true, subtree: true });
      setTimeout(function () {
        if (!seen) obs.disconnect();
      }, 10000);

      window.LSWallet.open(targetTab, openOpts);
    } catch (err) {
      app.error(err);
    }
  };

  var menu = [
    ['home', '创建投放', 'ri-rocket-line', false],
    ['mine', '我的广告', 'ri-megaphone-line', false],
    ['statistics', '数据统计', 'ri-line-chart-line', false],
    ['manage', '投放监控', 'ri-radar-line', true],
    ['slots', '版位与底价', 'ri-equalizer-line', true],
    ['blacklist', '黑名单管理', 'ri-forbid-2-line', true],
    ['logs', '操作与扣费日志', 'ri-file-list-3-line', true]
  ];

  function currentView() {
    var route = app.data.config.route;
    var path = location.pathname.replace(/\/$/, '');
    var suffix = path.slice(route.length).replace(/^\//, '');
    return menu.some(function (m) { return m[0] === suffix; }) ? suffix : 'home';
  }

  app.go = function (viewName) {
    if (current && current.dispose) current.dispose();
    var targetPath = app.data.config.route + (viewName === 'home' ? '' : '/' + viewName);
    window.history.pushState({ usdfanAdCenter: true }, '', targetPath);
    render();
  };

  app.reload = function () {
    return app.api('init').then(function (data) {
      app.data = data;
      renderHeading(currentView());
      if (current && current.reload) return current.reload();
      render();
    });
  };

  function renderAccount() {
    var viewer = app.data.viewer || {};
    if (!viewer.id) {
      return '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-secondary" data-action="login">' + app.t('登录账号') + '</button>';
    }
    var p = viewer.profile || {};
    var nickname = p.nickname || ('UID #' + viewer.id);
    return '<div class="usdfan-ad-topbar-right">' +
      '<div class="usdfan-ad-balance-pill">' +
      '<span>' + app.t('钱包可用') + '</span>' +
      '<strong>' + app.money(viewer.balance, app.currencyName()) + '</strong>' +
      '<button type="button" class="usdfan-ad-link-btn" data-action="global-recharge">' + app.t('充值') + '</button>' +
      '</div>' +
      '<a class="usdfan-ad-account" href="' + app.esc(p.link || '#') + '" target="_blank" rel="noopener noreferrer">' +
      (p.avatar ? '<img src="' + app.esc(p.avatar) + '" alt="" width="30" height="30">' : '<i class="remix-icon ri-user-line" aria-hidden="true"></i>') +
      '<span>' + app.esc(nickname) + '</span>' +
      '</a>' +
      '</div>';
  }

  function renderHeading(v) {
    var isAdmin = Boolean(app.data.viewer && app.data.viewer.is_admin);
    var sidebar = root.querySelector('[data-ua=sidebar]');
    var navHtml = menu
      .filter(function (m) { return !m[3] || isAdmin; })
      .map(function (m) {
        var divider = m[0] === 'manage' ? '<div class="usdfan-ad-menu-divider" role="separator"></div>' : '';
        return divider +
          '<button type="button" class="usdfan-ad-menu-item" data-action="nav-' + m[0] + '" aria-current="' + (m[0] === v ? 'page' : 'false') + '">' +
          '<i class="remix-icon ' + m[2] + '" aria-hidden="true"></i>' +
          '<span>' + app.esc(app.t(m[1])) + '</span>' +
          (m[3] ? '<small class="usdfan-ad-menu-tag">' + app.t('管理') + '</small>' : '') +
          '</button>';
      })
      .join('');

    sidebar.innerHTML =
      '<a class="usdfan-ad-brand" href="' + app.esc(app.data.config.route) + '">' +
      '<i class="remix-icon ri-funds-box-line" aria-hidden="true"></i>' +
      '<span>' + app.esc(app.data.config.title || app.t('广告中心')) + '</span>' +
      '</a>' +
      '<nav aria-label="' + app.esc(app.t('广告中心导航')) + '">' + navHtml + '</nav>' +
      '<footer class="usdfan-ad-sidebar-footer">' +
      '<span>usd.fan Ads</span>' +
      '<span>v' + app.esc(runtime.version || '2.0.0') + '</span>' +
      '</footer>';

    root.querySelector('[data-ua=heading]').innerHTML =
      '<a class="usdfan-ad-home-link" href="/">' +
      '<i class="remix-icon ri-arrow-left-line" aria-hidden="true"></i>' +
      '<span>' + app.t('返回论坛首页') + '</span>' +
      '</a>' +
      renderAccount();
  }

  function render() {
    if (disposed || !root) return;
    var v = currentView();
    if (LS.seo && typeof LS.seo.applyPath === 'function') {
      LS.seo.applyPath(location.pathname + location.search);
    }
    if (current && current.dispose) current.dispose();
    renderHeading(v);

    var body = root.querySelector('[data-ua=body]');
    app.body = body;
    app.root = root;

    var isAdminView = ['manage', 'slots', 'blacklist', 'logs'].includes(v);
    if (isAdminView && !(app.data.viewer && app.data.viewer.is_admin)) {
      body.innerHTML = '<section class="usdfan-ad-surface usdfan-ad-empty"><p>' + app.t('仅管理员可访问此管理页面。') + '</p></section>';
      return;
    }

    if (['mine', 'statistics'].includes(v) && !(app.data.viewer && app.data.viewer.id)) {
      body.innerHTML =
        '<section class="usdfan-ad-surface usdfan-ad-empty">' +
        '<h2>' + app.t('登录后管理您的竞价广告') + '</h2>' +
        '<p>' + app.t('查看实时排名、调整日预算抢位、修改推广素材或查询曝光点击趋势。') + '</p>' +
        '<button type="button" class="usdfan-ad-btn" data-action="login">' + app.t('立即登录') + '</button>' +
        '</section>';
      return;
    }

    if (v === 'home') {
      current = window.UsdfanAdPublic(app);
    } else if (v === 'statistics') {
      current = window.UsdfanAdStatistics(app);
    } else {
      current = window.UsdfanAdManagement(app, v);
    }
    Promise.resolve(current.render()).catch(app.error);
  }

  function loadScript(file, globalName) {
    if (window[globalName]) return Promise.resolve();
    return new Promise(function (resolve, reject) {
      LS.utils.loadJS(assets + file + '?v=' + version, {
        id: 'usdfan-ad-' + file.replace(/\W+/g, '-'),
        onload: resolve,
        onerror: function () {
          reject(new Error(app.t('页面脚本加载失败，请刷新重试')));
        }
      });
    });
  }

  function loadSystemSeo() {
    if (LS.seo) return Promise.resolve();
    var cdn = ((window.ls && window.ls.cdn_url) || '');
    var sysVer = encodeURIComponent((window.ls && window.ls.version) || '');
    return new Promise(function (resolve) {
      LS.utils.loadJS(cdn + '/static/js/seo.js?v=' + sysVer, {
        id: 'lightsns-page-seo',
        onload: resolve,
        onerror: resolve
      });
    });
  }

  var finish = LS.beginPageRender();
  Promise.all([
    loadSystemSeo(),
    loadScript('public.js', 'UsdfanAdPublic'),
    loadScript('management.js', 'UsdfanAdManagement'),
    loadScript('statistics.js', 'UsdfanAdStatistics'),
    loadScript('chart.js', 'UsdfanAdChart')
  ])
    .then(function () {
      return app.api('init');
    })
    .then(function (data) {
      app.data = data;
      return new Promise(function (resolve) {
        LS.tpl(assets + 'view.html?v=' + version, data, function (html) {
          LS.insertPageHtml(html);
          resolve();
        });
      });
    })
    .then(function () {
      root = document.getElementById('usdfan_ad_root');
      root.addEventListener('click', function (e) {
        var el = e.target.closest('[data-action]');
        if (!el || el.disabled) return;
        var action = el.dataset.action;
        if (action.startsWith('nav-')) {
          var target = action.slice(4);
          if ((target === 'mine' || target === 'statistics') && !app.data.viewer.id) {
            app.login();
            return;
          }
          app.go(target);
        } else if (action === 'login') {
          app.login();
        } else if (action === 'global-recharge') {
          app.openRecharge(function () { app.reload(); });
        } else if (current && current.click) {
          Promise.resolve(current.click(action, el, e)).catch(app.error);
        }
      });

      root.addEventListener('change', function (e) {
        if (current && current.change) current.change(e);
      });
      root.addEventListener('input', function (e) {
        if (current && current.input) current.input(e);
      });
      root.addEventListener('submit', function (e) {
        e.preventDefault();
        if (current && current.submit) {
          Promise.resolve(current.submit(e)).catch(app.error);
        }
      });

      function onPop() {
        if (root && root.isConnected) render();
      }
      window.addEventListener('popstate', onPop);

      var cleanupObserver = new MutationObserver(function () {
        if (root.isConnected) return;
        disposed = true;
        if (window.UsdfanAdCenterBoot === boot) delete window.UsdfanAdCenterBoot;
        if (current && current.dispose) current.dispose();
        cleanupObserver.disconnect();
        window.removeEventListener('popstate', onPop);
      });
      cleanupObserver.observe(document.body, { childList: true, subtree: true });

      render();
    })
    .catch(function (err) {
      if (root) {
        app.error(err);
      } else {
        LS.insertPageHtml(
          '<main class="usdfan-ad-root"><div class="usdfan-ad-empty"><p role="alert">' +
          app.esc(err && err.message ? err.message : String(err)) +
          '</p></div></main>'
        );
      }
    })
    .finally(function () {
      finish();
    });
})(window, document);
