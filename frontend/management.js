(function (window) {
  'use strict';

  window.UsdfanAdManagement = function (app, viewName) {
    var e = app.esc;
    var t = app.t;
    var isAdminView = ['manage', 'slots', 'blacklist', 'logs'].includes(viewName);

    var state = {
      view: viewName,
      page: 1,
      status: 'all',
      platform: 'all',
      keyword: '',
      logAction: 'all',
      data: null,
      seq: 0
    };
    var dead = false;
    var activeModal = null;

    function closeModal() {
      if (activeModal) {
        activeModal.close();
        activeModal = null;
      }
    }

    function actionLabel(act) {
      var map = {
        create_charge: t('首日扣费上线'),
        enable_placement: t('新增版位扣费'),
        renew_charge: t('24h 自动续扣'),
        renew_insufficient: t('余额不足停投'),
        bid_up_charge: t('加价补差抢位'),
        bid_down_schedule: t('预约下期降价'),
        resume_charge: t('续期恢复扣费'),
        resume: t('周期内免扣恢复'),
        pause: t('手动暂停'),
        period_end: t('周期结束停投'),
        creative_edit: t('修改图文素材'),
        ban_user: t('违规永久拉黑'),
        unban_user: t('解除黑名单'),
        config_save: t('修改版位规则')
      };
      return map[act] || act;
    }

    function renderUserLink(u, fallbackId) {
      if (!u || !u.id) return '<span>UID #' + Number(fallbackId || 0) + '</span>';
      var name = u.nickname || ('UID #' + u.id);
      return '<a class="usdfan-ad-user-chip" href="' + e(u.link || '#') + '" target="_blank" rel="noopener noreferrer">' +
        (u.avatar ? '<img src="' + e(u.avatar) + '" alt="" width="24" height="24">' : '') +
        '<span>' + e(name) + ' <small>#' + u.id + '</small></span>' +
        '</a>';
    }

    function renderPlacementRows(campaign, market, editable) {
      var slots = (market && market.slots) || {};
      var cname = (market && market.currency_name) || app.currencyName();
      var byPlat = {};
      (campaign.placements || []).forEach(function (p) { byPlat[p.platform] = p; });

      return ['pc', 'mobile'].map(function (plat) {
        var p = byPlat[plat];
        var sInfo = slots[plat] || { enabled: true, active_count: 0 };
        var sideText = plat === 'mobile' ? t('移动端信息流') : t('PC 信息流');

        if (!p) {
          if (!editable || campaign.status === 'offline') {
            return '<div class="usdfan-ad-place-line is-inactive"><span class="usdfan-ad-place-tag">' + e(sideText) + '</span><span class="usdfan-ad-muted">' + t('未投放') + '</span></div>';
          }
          return '<div class="usdfan-ad-place-line is-inactive">' +
            '<span class="usdfan-ad-place-tag">' + e(sideText) + '</span>' +
            '<span class="usdfan-ad-muted">' + t('未开启') + '</span>' +
            (sInfo.enabled
              ? '<button type="button" class="usdfan-ad-link-btn" data-action="open-bid" data-cid="' + campaign.id + '" data-platform="' + plat + '">' + t('开启此端投放') + '</button>'
              : '') +
            '</div>';
        }

        var rankBadge = p.status === 'active' && p.rank
          ? '<strong class="usdfan-ad-rank-pill' + (p.rank === 1 ? ' is-first' : '') + '">' + t('第 {$r} 名', { r: p.rank }) + ' / ' + Number(sInfo.active_count || p.rank) + '</strong>'
          : app.statusCell(p.status, p.pause_reason);

        var budgetInfo = '<span>' + app.money(p.daily_budget, cname) + '/' + t('天') + '</span>' +
          (p.next_daily_budget ? '<small class="usdfan-ad-next-budget">' + t('下轮改为 {$n}', { n: e(p.next_daily_budget) }) + '</small>' : '');

        var cycleInfo = p.status === 'active'
          ? '<small class="usdfan-ad-muted">' + t('本轮余 {$rem}', { rem: e(app.formatRemain(p.remaining_secs)) }) + '</small>'
          : (p.remaining_secs > 0
              ? '<small class="usdfan-ad-muted">' + t('已付余 {$rem}', { rem: e(app.formatRemain(p.remaining_secs)) }) + '</small>'
              : '');

        var controls = '';
        if (editable && campaign.status !== 'offline' && p.status !== 'offline') {
          var renewChecked = p.auto_renew ? ' checked' : '';
          controls =
            '<div class="usdfan-ad-place-actions">' +
            '<label class="usdfan-ad-renew-toggle" title="' + e(t('开启后每满 24 小时自动从钱包续扣下一轮预算')) + '">' +
            '<input type="checkbox" data-action="toggle-renew" data-cid="' + campaign.id + '" data-platform="' + plat + '"' + renewChecked + '>' +
            '<span>' + t('自动续投') + '</span>' +
            '</label>' +
            '<button type="button" class="usdfan-ad-link-btn" data-action="open-bid" data-cid="' + campaign.id + '" data-platform="' + plat + '">' +
            (p.status === 'active' ? t('改价/抢位') : t('改价')) + '</button>' +
            (p.status === 'active'
              ? '<button type="button" class="usdfan-ad-link-btn usdfan-ad-link-muted" data-action="pause-place" data-cid="' + campaign.id + '" data-platform="' + plat + '">' + t('暂停') + '</button>'
              : '<button type="button" class="usdfan-ad-link-btn" data-action="resume-place" data-cid="' + campaign.id + '" data-platform="' + plat + '">' + t('恢复投放') + '</button>') +
            '</div>';
        }

        return '<div class="usdfan-ad-place-line">' +
          '<div class="usdfan-ad-place-main">' +
          '<span class="usdfan-ad-place-tag">' + e(sideText) + '</span>' +
          rankBadge +
          budgetInfo +
          cycleInfo +
          '</div>' +
          controls +
          '</div>';
      }).join('');
    }

    function renderCampaignTable(res, forAdmin) {
      var rows = res.items || [];
      if (!rows.length) {
        return '<div class="usdfan-ad-empty">' +
          '<p>' + t('暂无符合条件的广告计划') + '</p>' +
          (!forAdmin ? '<button type="button" class="usdfan-ad-btn" data-action="nav-home">' + t('立即创建第一条竞价广告') + '</button>' : '') +
          '</div>';
      }
      var cname = (res.market && res.market.currency_name) || app.currencyName();
      var numFmt = (LS.fmt && LS.fmt.number) ? function (n) { return LS.fmt.number(Number(n)); } : function (n) { return Number(n).toLocaleString('zh-CN'); };

      return '<div class="usdfan-ad-table-scroll">' +
        '<table class="usdfan-ad-table usdfan-ad-campaign-table">' +
        '<thead><tr>' +
        '<th>' + (forAdmin ? t('推广内容与广告主') : t('推广内容')) + '</th>' +
        '<th>' + t('版位竞价排名与续投控制') + '</th>' +
        '<th>' + t('累计消耗') + '</th>' +
        '<th>' + t('曝光 / 点击 / CTR') + '</th>' +
        '<th>' + t('操作') + '</th>' +
        '</tr></thead>' +
        '<tbody>' +
        rows.map(function (c) {
          var ctrStr = c.ctr == null ? '-' : Number(c.ctr).toFixed(2) + '%';
          return '<tr>' +
            '<td>' +
            '<div class="usdfan-ad-creative-cell">' +
            (c.media_url ? '<img src="' + e(c.media_url) + '" alt="" width="72" height="54">' : '<span class="usdfan-ad-thumb-empty"><i class="remix-icon ri-image-line"></i></span>') +
            '<div class="usdfan-ad-creative-meta">' +
            '<strong>' + e(c.title) + '</strong>' +
            '<a href="' + e(c.link_url) + '" target="_blank" rel="noopener noreferrer" class="usdfan-ad-dest-link">' + e(c.link_url) + '</a>' +
            (forAdmin ? '<div class="usdfan-ad-owner-row">' + renderUserLink(c.user, c.owner_id) + ' · <small>计划 #' + c.id + '</small></div>' : '<small class="usdfan-ad-muted">#' + c.id + (c.status === 'offline' && c.offline_reason ? ' · ' + e(c.offline_reason) : '') + '</small>') +
            '</div>' +
            '</div>' +
            '</td>' +
            '<td><div class="usdfan-ad-place-group">' + renderPlacementRows(c, res.market, !forAdmin) + '</div></td>' +
            '<td class="usdfan-ad-num-col">' + app.money(c.total_spent, cname) + '</td>' +
            '<td class="usdfan-ad-num-col">' +
            '<span>' + e(numFmt(c.shows)) + ' / ' + e(numFmt(c.clicks)) + '</span>' +
            '<small>' + e(ctrStr) + '</small>' +
            '</td>' +
            '<td class="usdfan-ad-actions-col">' +
            '<button type="button" class="usdfan-ad-link-btn" data-action="preview-campaign" data-cid="' + c.id + '">' + t('预览') + '</button>' +
            (!forAdmin && c.status !== 'offline'
              ? '<button type="button" class="usdfan-ad-link-btn" data-action="open-creative" data-cid="' + c.id + '">' + t('改素材') + '</button>'
              : '') +
            '<button type="button" class="usdfan-ad-link-btn" data-action="jump-stat" data-cid="' + c.id + '">' + t('统计') + '</button>' +
            (forAdmin
              ? '<button type="button" class="usdfan-ad-link-btn usdfan-ad-link-danger" data-action="ban-owner" data-uid="' + c.owner_id + '" data-cid="' + c.id + '">' + t('违规拉黑') + '</button>'
              : '') +
            '</td>' +
            '</tr>';
        }).join('') +
        '</tbody></table></div>' +
        app.pager(res);
    }

    function renderFilterControls(forAdmin) {
      return '<form class="usdfan-ad-filter-bar" data-form="campaign-filter">' +
        '<div class="usdfan-ad-segmented" role="tablist">' +
        [['all', t('全部')], ['active', t('投放中')], ['paused', t('已暂停')], ['offline', t('已下架')]].map(function (st) {
          return '<button type="button" role="tab" aria-selected="' + (state.status === st[0]) + '" data-action="filter-status" data-status="' + st[0] + '">' + e(st[1]) + '</button>';
        }).join('') +
        '</div>' +
        (forAdmin
          ? '<select class="ls-ui-render" name="platform"><option value="all"' + (state.platform === 'all' ? ' selected' : '') + '>' + t('全部端') + '</option><option value="pc"' + (state.platform === 'pc' ? ' selected' : '') + '>PC 信息流</option><option value="mobile"' + (state.platform === 'mobile' ? ' selected' : '') + '>' + t('移动端信息流') + '</option></select>'
          : '') +
        '<input type="text" name="keyword" value="' + e(state.keyword) + '" placeholder="' + e(forAdmin ? t('搜索标题 / 链接 / UID') : t('搜索广告标题或文案')) + '">' +
        '<button type="submit" class="usdfan-ad-btn usdfan-ad-btn-secondary">' + t('筛选') + '</button>' +
        '</form>';
    }

    async function loadMine() {
      var curSeq = ++state.seq;
      var res = await app.api('my_campaigns', {
        page: state.page,
        status: state.status,
        keyword: state.keyword
      });
      if (dead || curSeq !== state.seq) return;
      state.data = res;
      if (app.data) {
        app.data.market = res.market;
        if (app.data.viewer) app.data.viewer.balance = res.balance;
      }
      var resultsBox = app.body.querySelector('[data-ua=results]');
      if (resultsBox) resultsBox.innerHTML = renderCampaignTable(res, false);
    }

    async function loadAdminManage() {
      var curSeq = ++state.seq;
      var res = await app.api('admin_campaigns', {
        page: state.page,
        status: state.status,
        platform: state.platform,
        keyword: state.keyword
      });
      if (dead || curSeq !== state.seq) return;
      state.data = res;
      if (app.data) app.data.market = res.market;

      var kpiBox = app.body.querySelector('[data-ua=admin-kpis]');
      if (kpiBox && res.summary) {
        var slots = (res.market && res.market.slots) || {};
        var cname = res.summary.currency_name || app.currencyName();
        kpiBox.innerHTML =
          '<dl class="usdfan-ad-kpi-grid usdfan-ad-kpi-four">' +
          '<div><dt>' + t('当前在投计划') + '</dt><dd>' + Number(res.summary.active_campaigns || 0) + '</dd></div>' +
          '<div><dt>' + t('累计广告收入') + '</dt><dd>' + app.money(res.summary.cumulative_revenue, cname) + '</dd></div>' +
          '<div><dt>' + t('PC / 移动当前最高日出价') + '</dt><dd>' + e((slots.pc && slots.pc.top_bid) || '-') + ' / ' + e((slots.mobile && slots.mobile.top_bid) || '-') + '</dd></div>' +
          '<div><dt>' + t('已拉黑违规 UID') + '</dt><dd>' + Number(res.summary.blacklisted_users || 0) + '</dd></div>' +
          '</dl>';
      }

      var resultsBox = app.body.querySelector('[data-ua=results]');
      if (resultsBox) resultsBox.innerHTML = renderCampaignTable(res, true);
    }

    async function loadSlotsConfig() {
      var curSeq = ++state.seq;
      var cfg = await app.api('admin_config');
      if (dead || curSeq !== state.seq) return;
      state.data = cfg;
      var box = app.body.querySelector('[data-ua=results]');
      if (!box) return;

      var enabledCurrencies = (cfg.currencies || []).filter(function (c) { return c.enabled; });
      var currencyOptions = enabledCurrencies.map(function (c) {
        return '<option value="' + e(c.key) + '"' + (c.key === cfg.currency ? ' selected' : '') + '>' +
          e(c.name) + ' (' + e(c.key) + ' · ' + c.decimals + t('位小数') + ')</option>';
      }).join('');

      var curVer = (window.module && window.module.version) || '';

      box.innerHTML =
        '<div class="usdfan-ad-update-banner">' +
        '<div class="usdfan-ad-update-head">' +
        '<div>' +
        '<h3>' + t('版本与 GitHub 在线更新') + '</h3>' +
        '<p class="usdfan-ad-muted">' + t('当前版本 v{$ver} · 连接公开仓库 usdfan/ad-center Releases 在线检测与一键热升级', { ver: e(curVer) }) + '</p>' +
        '</div>' +
        '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-secondary" data-action="check-github-update"><i class="remix-icon ri-download-cloud-2-line" aria-hidden="true"></i><span>' + t('检查 GitHub 更新') + '</span></button>' +
        '</div>' +
        '<div class="usdfan-ad-update-result" data-ua="update-status" hidden></div>' +
        '</div>' +

        '<form data-form="save-config" class="usdfan-ad-config-form">' +
        '<div class="usdfan-ad-config-section">' +
        '<h3>' + t('全局结算货币') + '</h3>' +
        '<label class="usdfan-ad-field">' +
        '<span>' + t('主程序结算币种') + '</span>' +
        '<select class="ls-ui-render" name="currency" required>' + currencyOptions + '</select>' +
        '</label>' +
        '<p class="usdfan-ad-muted">' + t('直接联动主程序钱包扣费与在线充值；当有在投广告正在使用原币种时，需等其周期结束或下架后方可切换币种。') + '</p>' +
        '</div>' +

        '<div class="usdfan-ad-config-section">' +
        '<h3>' + t('信息流版位开关与最低起投日预算') + '</h3>' +
        '<div class="usdfan-ad-two-cols">' +
        '<div class="usdfan-ad-slot-config-box">' +
        '<label class="usdfan-ad-check-title"><input type="checkbox" name="pc_enabled" value="1"' + (cfg.pc_enabled ? ' checked' : '') + '><span>' + t('开放 PC 首页信息流广告') + '</span></label>' +
        '<label class="usdfan-ad-field"><span>' + t('PC 最低起投日预算') + '</span><input type="text" inputmode="decimal" name="pc_min_budget" value="' + e(cfg.pc_min_budget) + '" required></label>' +
        '</div>' +
        '<div class="usdfan-ad-slot-config-box">' +
        '<label class="usdfan-ad-check-title"><input type="checkbox" name="mobile_enabled" value="1"' + (cfg.mobile_enabled ? ' checked' : '') + '><span>' + t('开放移动端信息流广告') + '</span></label>' +
        '<label class="usdfan-ad-field"><span>' + t('移动端最低起投日预算') + '</span><input type="text" inputmode="decimal" name="mobile_min_budget" value="' + e(cfg.mobile_min_budget) + '" required></label>' +
        '</div>' +
        '</div>' +
        '</div>' +

        '<div class="usdfan-ad-config-section">' +
        '<h3>' + t('信息流穿插密度与素材限制') + '</h3>' +
        '<div class="usdfan-ad-three-cols">' +
        '<label class="usdfan-ad-field"><span>' + t('每隔几条帖子插 1 条广告') + '</span><input type="number" name="feed_interval" min="1" max="50" value="' + Number(cfg.feed_interval || 5) + '" required></label>' +
        '<label class="usdfan-ad-field"><span>' + t('单屏最多插入广告条数') + '</span><input type="number" name="feed_max" min="1" max="20" value="' + Number(cfg.feed_max || 5) + '" required></label>' +
        '<label class="usdfan-ad-field"><span>' + t('单张配图大小上限 (MB)') + '</span><input type="number" name="max_image_mb" min="1" max="50" value="' + Number(cfg.max_image_mb || 10) + '" required></label>' +
        '</div>' +
        '</div>' +

        '<div class="usdfan-ad-form-actions">' +
        '<button type="submit" class="usdfan-ad-btn">' + t('保存版位与竞价配置') + '</button>' +
        '</div>' +
        '</form>';

      if (LS.ui && LS.ui.formEnhance) LS.ui.formEnhance.render(box);
    }

    async function loadBlacklist() {
      var curSeq = ++state.seq;
      var res = await app.api('blacklist_list', {
        page: state.page,
        keyword: state.keyword
      });
      if (dead || curSeq !== state.seq) return;
      state.data = res;
      var box = app.body.querySelector('[data-ua=results]');
      if (!box) return;
      var items = res.items || [];
      if (!items.length) {
        box.innerHTML = '<div class="usdfan-ad-empty"><p>' + t('当前黑名单为空') + '</p></div>';
        return;
      }

      box.innerHTML =
        '<div class="usdfan-ad-table-scroll">' +
        '<table class="usdfan-ad-table">' +
        '<thead><tr><th>' + t('被拉黑用户') + '</th><th>' + t('违规原因') + '</th><th>' + t('操作管理员') + '</th><th>' + t('拉黑时间') + '</th><th>' + t('操作') + '</th></tr></thead>' +
        '<tbody>' +
        items.map(function (r) {
          return '<tr>' +
            '<td>' + renderUserLink(r.user, r.user_id) + '</td>' +
            '<td>' + e(r.reason) + '</td>' +
            '<td>' + renderUserLink(r.operator, r.operator_id) + '</td>' +
            '<td>' + e(app.formatTime(r.created_at)) + '</td>' +
            '<td><button type="button" class="usdfan-ad-link-btn" data-action="unban-uid" data-uid="' + r.user_id + '">' + t('解除拉黑') + '</button></td>' +
            '</tr>';
        }).join('') +
        '</tbody></table></div>' +
        app.pager(res);
    }

    async function loadLogs() {
      var curSeq = ++state.seq;
      var res = await app.api('audit_logs', {
        page: state.page,
        log_action: state.logAction
      });
      if (dead || curSeq !== state.seq) return;
      state.data = res;
      var box = app.body.querySelector('[data-ua=results]');
      if (!box) return;
      var items = res.items || [];
      if (!items.length) {
        box.innerHTML = '<div class="usdfan-ad-empty"><p>' + t('暂无审计与扣费记录') + '</p></div>';
        return;
      }

      box.innerHTML =
        '<div class="usdfan-ad-table-scroll">' +
        '<table class="usdfan-ad-table">' +
        '<thead><tr><th>' + t('时间') + '</th><th>' + t('动作类型') + '</th><th>' + t('操作人 / 目标用户') + '</th><th>' + t('变动金额') + '</th><th>' + t('详情与审计快照') + '</th></tr></thead>' +
        '<tbody>' +
        items.map(function (r) {
          var snapshotHtml = '';
          if (r.action === 'creative_edit' && r.detail && r.detail.before && r.detail.after) {
            var bf = r.detail.before;
            var af = r.detail.after;
            snapshotHtml =
              '<details class="usdfan-ad-diff-box">' +
              '<summary>' + t('查看修改前后素材快照') + '</summary>' +
              '<div class="usdfan-ad-diff-grid">' +
              '<div><strong>' + t('修改前') + '</strong><p>' + e(bf.title) + '</p><p>' + e(bf.content) + '</p><small>' + e(bf.link_url) + '</small></div>' +
              '<div><strong>' + t('修改后') + '</strong><p>' + e(af.title) + '</p><p>' + e(af.content) + '</p><small>' + e(af.link_url) + '</small></div>' +
              '</div>' +
              '</details>';
          }
          return '<tr>' +
            '<td>' + e(app.formatTime(r.created_at)) + '</td>' +
            '<td>' + e(actionLabel(r.action)) + (r.campaign_id ? ' <small class="usdfan-ad-muted">#' + r.campaign_id + '</small>' : '') + '</td>' +
            '<td>' + renderUserLink(r.actor, r.actor_id) +
            (r.target_user_id && r.target_user_id !== r.actor_id ? ' → ' + renderUserLink(r.target_user, r.target_user_id) : '') +
            '</td>' +
            '<td class="usdfan-ad-num-col">' + (r.amount ? e(r.amount + ' ' + r.currency) : '-') + '</td>' +
            '<td>' + e(r.summary) + snapshotHtml + '</td>' +
            '</tr>';
        }).join('') +
        '</tbody></table></div>' +
        app.pager(res);
    }

    async function load() {
      if (state.view === 'mine') return loadMine();
      if (state.view === 'manage') return loadAdminManage();
      if (state.view === 'slots') return loadSlotsConfig();
      if (state.view === 'blacklist') return loadBlacklist();
      if (state.view === 'logs') return loadLogs();
    }

    async function render() {
      var titles = {
        mine: [t('我的竞价广告'), t('实时查看各端排位、随时加价抢占榜一、开关 24h 自动续投或在线替换素材。')],
        manage: [t('全站在投监控'), t('查看全站实时竞价队列与消耗表现，发现违规素材可一键下架并永久拉黑 UID。')],
        slots: [t('版位与底价设置'), t('统一配置主程序结算币种、PC 与移动端信息流起投底价及穿插频率。')],
        blacklist: [t('广告黑名单管理'), t('被拉黑 UID 名下所有广告永久下架且禁止再次创建或恢复投放。')],
        logs: [t('操作与扣费审计日志'), t('完整留存每一笔首日扣费、24h 续扣、补差抢位、改素材前后快照与风控操作。')]
      };
      var pair = titles[state.view] || titles.mine;

      var topExtra = '';
      if (state.view === 'mine') {
        topExtra = '<button type="button" class="usdfan-ad-btn" data-action="nav-home"><i class="remix-icon ri-add-line" aria-hidden="true"></i><span>' + t('新建投放') + '</span></button>';
      } else if (state.view === 'blacklist') {
        topExtra = '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-danger" data-action="manual-ban"><i class="remix-icon ri-forbid-2-line" aria-hidden="true"></i><span>' + t('手动添加拉黑 UID') + '</span></button>';
      }

      var filterHtml = '';
      if (state.view === 'mine') filterHtml = renderFilterControls(false);
      else if (state.view === 'manage') filterHtml = '<div data-ua="admin-kpis"></div>' + renderFilterControls(true);
      else if (state.view === 'blacklist') {
        filterHtml =
          '<form class="usdfan-ad-filter-bar" data-form="blacklist-filter">' +
          '<input type="text" name="keyword" value="' + e(state.keyword) + '" placeholder="' + e(t('按 UID 或拉黑原因搜索')) + '">' +
          '<button type="submit" class="usdfan-ad-btn usdfan-ad-btn-secondary">' + t('搜索') + '</button>' +
          '</form>';
      } else if (state.view === 'logs') {
        filterHtml =
          '<form class="usdfan-ad-filter-bar" data-form="logs-filter">' +
          '<select class="ls-ui-render" name="log_action">' +
          [
            ['all', t('全部记录类型')],
            ['create_charge', t('首日扣费上线')],
            ['renew_charge', t('24h 自动续扣')],
            ['bid_up_charge', t('加价补差抢位')],
            ['bid_down_schedule', t('预约下期降价')],
            ['creative_edit', t('修改图文素材')],
            ['renew_insufficient', t('余额不足停投')],
            ['ban_user', t('违规永久拉黑')],
            ['unban_user', t('解除黑名单')],
            ['config_save', t('修改版位规则')]
          ].map(function (opt) {
            return '<option value="' + opt[0] + '"' + (state.logAction === opt[0] ? ' selected' : '') + '>' + e(opt[1]) + '</option>';
          }).join('') +
          '</select>' +
          '<button type="submit" class="usdfan-ad-btn usdfan-ad-btn-secondary">' + t('筛选日志') + '</button>' +
          '</form>';
      }

      app.body.innerHTML =
        '<section class="usdfan-ad-surface usdfan-ad-panel-block">' +
        '<div class="usdfan-ad-section-bar">' +
        '<div><h2>' + e(pair[0]) + '</h2><p>' + e(pair[1]) + '</p></div>' +
        '<div class="usdfan-ad-bar-actions">' +
        topExtra +
        '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-secondary" data-action="refresh"><i class="remix-icon ri-refresh-line" aria-hidden="true"></i><span>' + t('刷新') + '</span></button>' +
        '</div>' +
        '</div>' +
        filterHtml +
        '<div data-ua="results"><div class="usdfan-ad-empty">' + t('正在读取…') + '</div></div>' +
        '</section>';

      if (LS.ui && LS.ui.formEnhance) LS.ui.formEnhance.render(app.body);
      await load();
    }

    function findCampaign(cid) {
      return ((state.data && state.data.items) || []).find(function (x) {
        return Number(x.id) === Number(cid);
      });
    }

    function openPreviewModal(cid) {
      var camp = findCampaign(cid);
      if (!camp) return;
      var side = 'pc';
      var pop = app.modal(
        t('广告预览：{$title}', { title: camp.title }),
        '<div class="usdfan-ad-modal-preview">' +
        '<div class="usdfan-ad-segmented" role="tablist">' +
        '<button type="button" role="tab" aria-selected="true" data-modal-side="pc">PC 信息流</button>' +
        '<button type="button" role="tab" aria-selected="false" data-modal-side="mobile">' + t('移动端信息流') + '</button>' +
        '</div>' +
        '<div data-modal-stage>' + app.feedPreview(camp, 'pc') + '</div>' +
        '</div>'
      );
      pop.el.addEventListener('click', function (ev) {
        var btn = ev.target.closest('[data-modal-side]');
        if (!btn) return;
        side = btn.dataset.modalSide;
        pop.el.querySelectorAll('[data-modal-side]').forEach(function (b) {
          b.setAttribute('aria-selected', String(b.dataset.modalSide === side));
        });
        pop.el.querySelector('[data-modal-stage]').innerHTML = app.feedPreview(camp, side);
      });
    }

    function openBidModal(cid, platform) {
      var camp = findCampaign(cid);
      if (!camp) return;
      var market = (state.data && state.data.market) || app.data.market || {};
      var slotInfo = (market.slots && market.slots[platform]) || { enabled: true, min_budget: '10.00', active_bids: [] };
      var place = (camp.placements || []).find(function (p) { return p.platform === platform; });
      var dec = app.decimals();
      var cname = app.currencyName();
      var sideName = app.sideLabel(platform);

      var initialBudget = place ? place.daily_budget : slotInfo.min_budget;
      var oldUnits = place ? app.parseUnits(place.daily_budget, dec) : null;
      var isLive = Boolean(place && place.status === 'active' && place.remaining_secs > 0);
      var isPausedWithPaid = Boolean(place && place.status !== 'active' && place.remaining_secs > 0);

      closeModal();
      activeModal = app.modal(
        (place ? t('调整日预算与排名：') : t('新增版位投放：')) + sideName,
        '<form data-modal-form="bid" class="usdfan-ad-modal-form">' +
        '<p class="usdfan-ad-muted">' +
        t('最低起投 {$min} {$c}/天', { min: e(slotInfo.min_budget), c: e(cname) }) +
        (slotInfo.top_bid ? ' · ' + t('当前第 1 名出价 {$top} {$c}/天', { top: e(slotInfo.top_bid), c: e(cname) }) : ' · ' + t('当前暂无竞争')) +
        (place ? ' · ' + t('您当前日预算 {$cur} {$c}/天', { cur: e(place.daily_budget), c: e(cname) }) : '') +
        '</p>' +
        '<label class="usdfan-ad-field">' +
        '<span>' + t('新日预算 ({$c}/天)', { c: e(cname) }) + '</span>' +
        '<input type="text" inputmode="decimal" name="daily_budget" value="' + e(initialBudget) + '" required autocomplete="off">' +
        '</label>' +
        (place && place.status !== 'active'
          ? '<label class="usdfan-ad-check-title"><input type="checkbox" name="resume" value="1" checked><span>' + t('保存后同时立即恢复展示') + '</span></label>'
          : '') +
        '<div class="usdfan-ad-quote-callout" data-modal-quote></div>' +
        '<div class="usdfan-ad-modal-actions">' +
        '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-secondary" data-modal-close>' + t('取消') + '</button>' +
        '<button type="submit" class="usdfan-ad-btn" data-modal-submit>' + t('确认提交') + '</button>' +
        '</div>' +
        '</form>',
        { closeOnOverlay: false }
      );

      var form = activeModal.el.querySelector('form');
      var quoteBox = activeModal.el.querySelector('[data-modal-quote]');
      var submitBtn = activeModal.el.querySelector('[data-modal-submit]');

      function refreshQuote() {
        var val = form.elements.daily_budget.value;
        var wantResume = form.elements.resume ? form.elements.resume.checked : false;
        var newU = app.parseUnits(val, dec);
        var minU = app.parseUnits(slotInfo.min_budget, dec) || 0;

        if (newU == null || newU < minU) {
          quoteBox.innerHTML = '<span class="usdfan-ad-text-warn">' + t('请输入不低于 {$min} {$c} 的有效日预算', { min: e(slotInfo.min_budget), c: e(cname) }) + '</span>';
          submitBtn.disabled = true;
          return;
        }
        submitBtn.disabled = false;

        var predRank = app.predictRank(slotInfo.active_bids || [], newU, dec, isLive ? oldUnits : null);
        if (!place) {
          quoteBox.innerHTML = t('将立即扣除首轮（24h）预算 {$amt} {$c} 并上线，预计排第 {$r} 名。', {
            amt: e(app.formatUnits(newU, dec)),
            c: e(cname),
            r: predRank
          });
          return;
        }
        if (isLive) {
          if (newU > oldUnits) {
            var deltaU = app.calcBidUpCharge(oldUnits, newU, place.remaining_secs);
            quoteBox.innerHTML = t('本轮剩余 {$rem}，按比例折算需当场补扣差价 {$delta} {$c}，支付后立即升至预计第 {$r} 名（下一轮起按 {$amt}/天 续扣）。', {
              rem: e(app.formatRemain(place.remaining_secs)),
              delta: e(app.formatUnits(deltaU, dec)),
              c: e(cname),
              r: predRank,
              amt: e(app.formatUnits(newU, dec))
            });
          } else if (newU < oldUnits) {
            quoteBox.innerHTML = t('调低预算当期不退差价：本轮剩余 {$rem} 内继续保持原出价与排名，下一 24h 续费周期起按 {$amt} {$c}/天 扣费。', {
              rem: e(app.formatRemain(place.remaining_secs)),
              amt: e(app.formatUnits(newU, dec)),
              c: e(cname)
            });
          } else {
            quoteBox.innerHTML = place.next_daily_budget
              ? t('将取消已预约的下期降价，继续维持 {$amt} {$c}/天。', { amt: e(place.daily_budget), c: e(cname) })
              : t('与当前生效日预算一致。');
          }
          return;
        }

        // Currently paused
        if (!wantResume) {
          quoteBox.innerHTML = t('仅保存下次恢复时的日预算设置，当前保持暂停状态不扣费。');
        } else if (isPausedWithPaid) {
          if (newU > oldUnits) {
            var d2 = app.calcBidUpCharge(oldUnits, newU, place.remaining_secs);
            quoteBox.innerHTML = t('当前仍在已付费周期内（余 {$rem}），恢复并加价仅需补差价 {$delta} {$c}，预计排第 {$r} 名。', {
              rem: e(app.formatRemain(place.remaining_secs)),
              delta: e(app.formatUnits(d2, dec)),
              c: e(cname),
              r: predRank
            });
          } else {
            quoteBox.innerHTML = t('当前仍在已付费周期内（余 {$rem}），本次恢复免重复扣费！', {
              rem: e(app.formatRemain(place.remaining_secs))
            });
          }
        } else {
          quoteBox.innerHTML = t('上一周期已结束，恢复投放将扣除新一轮（24h）预算 {$amt} {$c}，预计排第 {$r} 名。', {
            amt: e(app.formatUnits(newU, dec)),
            c: e(cname),
            r: predRank
          });
        }
      }

      refreshQuote();
      form.addEventListener('input', refreshQuote);
      form.addEventListener('change', refreshQuote);
      activeModal.el.querySelector('[data-modal-close]').addEventListener('click', closeModal);
      form.addEventListener('submit', async function (ev) {
        ev.preventDefault();
        if (submitBtn.disabled) return;
        submitBtn.disabled = true;
        try {
          await app.api('update_bid', {
            campaign_id: camp.id,
            platform: platform,
            daily_budget: form.elements.daily_budget.value,
            resume: form.elements.resume && form.elements.resume.checked ? '1' : '0'
          });
          app.toast(t('预算与竞价状态已更新'));
          closeModal();
          await app.reload();
        } catch (err) {
          app.error(err);
          submitBtn.disabled = false;
        }
      });
    }

    function openCreativeModal(cid) {
      var camp = findCampaign(cid);
      if (!camp) return;
      var draft = {
        media_id: camp.media_id,
        media_url: camp.media_url
      };

      closeModal();
      activeModal = app.modal(
        t('修改推广素材与文案'),
        '<form data-modal-form="creative" class="usdfan-ad-modal-form">' +
        '<label class="usdfan-ad-field"><span>' + t('广告标题') + '</span><input type="text" name="title" maxlength="80" value="' + e(camp.title) + '" required></label>' +
        '<div class="usdfan-ad-field">' +
        '<span>' + t('推广配图') + '</span>' +
        '<div class="usdfan-ad-upload-stage" data-modal-pick role="button" tabindex="0">' +
        '<img src="' + e(draft.media_url) + '" alt="" data-modal-img>' +
        '</div>' +
        '<div class="usdfan-ad-upload-bar">' +
        '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-secondary" data-modal-pick><i class="remix-icon ri-upload-2-line" aria-hidden="true"></i><span>' + t('更换配图') + '</span></button>' +
        '<span class="usdfan-ad-muted">' + t('保存后实时生效，修改记录自动写入审计日志') + '</span>' +
        '</div>' +
        '</div>' +
        '<label class="usdfan-ad-field"><span>' + t('推广文案') + '</span><textarea name="content" rows="3" maxlength="500">' + e(camp.content) + '</textarea></label>' +
        '<label class="usdfan-ad-field"><span>' + t('落地页链接') + '</span><input type="url" name="link_url" value="' + e(camp.link_url) + '" required></label>' +
        '<div class="usdfan-ad-modal-actions">' +
        '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-secondary" data-modal-close>' + t('取消') + '</button>' +
        '<button type="submit" class="usdfan-ad-btn" data-modal-submit>' + t('保存并立即生效') + '</button>' +
        '</div>' +
        '</form>',
        { closeOnOverlay: false }
      );

      var form = activeModal.el.querySelector('form');
      var submitBtn = activeModal.el.querySelector('[data-modal-submit]');
      activeModal.el.querySelector('[data-modal-close]').addEventListener('click', closeModal);
      activeModal.el.addEventListener('click', function (ev) {
        var pickTrigger = ev.target.closest('[data-modal-pick]');
        if (!pickTrigger) return;
        app.pickImage(pickTrigger, function (picked) {
          draft.media_id = picked.media_id;
          draft.media_url = picked.url;
          var img = activeModal && activeModal.el.querySelector('[data-modal-img]');
          if (img) img.src = picked.url;
        });
      });

      form.addEventListener('submit', async function (ev) {
        ev.preventDefault();
        if (!form.reportValidity() || submitBtn.disabled) return;
        submitBtn.disabled = true;
        try {
          await app.api('update_creative', {
            campaign_id: camp.id,
            title: form.elements.title.value,
            content: form.elements.content.value,
            link_url: form.elements.link_url.value,
            media_id: draft.media_id
          });
          app.toast(t('广告素材已更新并实时生效'));
          closeModal();
          await load();
        } catch (err) {
          app.error(err);
          submitBtn.disabled = false;
        }
      });
    }

    function openBanModal(presetUid, campaignId) {
      closeModal();
      activeModal = app.modal(
        t('永久拉黑违规用户并下架全部广告'),
        '<form class="usdfan-ad-modal-form">' +
        '<p class="usdfan-ad-text-warn">' + t('拉黑后将立即强制下架该用户名下所有广告（当期已扣费用不退），且永久禁止该 UID 再次创建或恢复任何广告。') + '</p>' +
        '<label class="usdfan-ad-field"><span>' + t('目标用户 UID') + '</span><input type="number" name="target_user_id" min="1" step="1" value="' + (presetUid ? Number(presetUid) : '') + '"' + (presetUid ? ' readonly' : '') + ' required placeholder="输入用户数字 UID"></label>' +
        '<label class="usdfan-ad-field"><span>' + t('违规原因（必填，将记录审计日志并通知该用户）') + '</span><textarea name="reason" rows="3" maxlength="500" required placeholder="' + e(t('填写违规情况或下架原因')) + '"></textarea></label>' +
        '<div class="usdfan-ad-modal-actions">' +
        '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-secondary" data-modal-close>' + t('取消') + '</button>' +
        '<button type="submit" class="usdfan-ad-btn usdfan-ad-btn-danger" data-modal-submit>' + t('确认下架并永久拉黑') + '</button>' +
        '</div>' +
        '</form>',
        { closeOnOverlay: false }
      );

      var form = activeModal.el.querySelector('form');
      var submitBtn = activeModal.el.querySelector('[data-modal-submit]');
      activeModal.el.querySelector('[data-modal-close]').addEventListener('click', closeModal);
      form.addEventListener('submit', async function (ev) {
        ev.preventDefault();
        if (!form.reportValidity() || submitBtn.disabled) return;
        submitBtn.disabled = true;
        try {
          await app.api('ban_user', {
            target_user_id: form.elements.target_user_id.value,
            campaign_id: campaignId || 0,
            reason: form.elements.reason.value
          });
          app.toast(t('已永久拉黑该用户并下架其全部广告'));
          closeModal();
          await load();
        } catch (err) {
          app.error(err);
          submitBtn.disabled = false;
        }
      });
    }

    return {
      render: render,
      reload: load,
      dispose: function () {
        dead = true;
        state.seq++;
        closeModal();
      },
      click: async function (action, el) {
        if (action === 'refresh') return load();
        if (action === 'page') {
          state.page = Math.max(1, Number(el.dataset.page || 1));
          return load();
        }
        if (action === 'filter-status') {
          state.status = el.dataset.status || 'all';
          state.page = 1;
          app.body.querySelectorAll('[data-action=filter-status]').forEach(function (b) {
            b.setAttribute('aria-selected', String(b.dataset.status === state.status));
          });
          return load();
        }
        if (action === 'preview-campaign') {
          openPreviewModal(el.dataset.cid);
          return;
        }
        if (action === 'jump-stat') {
          var route = app.data.config.route + '/statistics?campaign_id=' + encodeURIComponent(el.dataset.cid) + (isAdminView ? '&scope=all' : '');
          window.history.pushState({ usdfanAdCenter: true }, '', route);
          app.reload();
          return;
        }
        if (action === 'open-bid') {
          openBidModal(el.dataset.cid, el.dataset.platform);
          return;
        }
        if (action === 'open-creative') {
          openCreativeModal(el.dataset.cid);
          return;
        }
        if (action === 'pause-place') {
          var cid = el.dataset.cid;
          var plat = el.dataset.platform;
          app.confirm(
            t('暂停该端展示'),
            t('暂停后广告将立即停止在 {$side} 展示；已扣除的当前 24h 周期费用不按小时退还（在本轮到期前恢复展示免重复扣费）。', { side: app.sideLabel(plat) }),
            async function () {
              await app.api('placement_action', { campaign_id: cid, platform: plat, op: 'pause' });
              app.toast(t('已暂停展示'));
              await load();
            }
          );
          return;
        }
        if (action === 'resume-place') {
          var rCid = el.dataset.cid;
          var rPlat = el.dataset.platform;
          var camp = findCampaign(rCid);
          var place = camp && (camp.placements || []).find(function (p) { return p.platform === rPlat; });
          if (!place) return;
          var msg = place.remaining_secs > 0
            ? t('当前仍在已付费周期内（剩余 {$rem}），恢复展示不额外扣费，确认立即恢复吗？', { rem: app.formatRemain(place.remaining_secs) })
            : t('将从钱包扣除新一轮（24h）日预算 {$amt} {$c} 并立即恢复上线，确认继续吗？', { amt: place.daily_budget, c: app.currencyName() });
          app.confirm(t('恢复广告投放'), msg, async function () {
            await app.api('placement_action', { campaign_id: rCid, platform: rPlat, op: 'resume' });
            app.toast(t('已恢复投放'));
            await app.reload();
          });
          return;
        }
        if (action === 'ban-owner') {
          openBanModal(el.dataset.uid, el.dataset.cid);
          return;
        }
        if (action === 'manual-ban') {
          openBanModal('', 0);
          return;
        }
        if (action === 'check-github-update') {
          var stBox = app.body.querySelector('[data-ua=update-status]');
          if (!stBox) return;
          stBox.hidden = false;
          stBox.innerHTML = '<span class="usdfan-ad-muted">' + t('正在向 GitHub 查询最新发布版本…') + '</span>';
          el.disabled = true;
          try {
            var info = await app.api('check_update');
            state.updateInfo = info;
            if (!info.has_update) {
              stBox.innerHTML = '<span>' + t('当前已是最新版本 v{$cur}（GitHub 最新 Release：v{$lat}）', { cur: e(info.current_version), lat: e(info.latest_version) }) + '</span>';
            } else {
              stBox.innerHTML =
                '<div class="usdfan-ad-update-found">' +
                '<div><strong>' + t('发现新版本：v{$cur} -> v{$lat}', { cur: e(info.current_version), lat: e(info.latest_version) }) + '</strong>' +
                (info.release_notes ? '<p class="usdfan-ad-muted">' + e(info.release_notes) + '</p>' : '') +
                '</div>' +
                (info.has_package
                  ? '<button type="button" class="usdfan-ad-btn" data-action="apply-github-update">' + t('一键在线升级至 v{$lat}', { lat: e(info.latest_version) }) + '</button>'
                  : '<a class="usdfan-ad-btn usdfan-ad-btn-secondary" href="' + e(info.html_url) + '" target="_blank" rel="noopener">' + t('查看 GitHub 构建进度') + '</a>') +
                '</div>';
            }
          } finally {
            if (el.isConnected) el.disabled = false;
          }
          return;
        }
        if (action === 'apply-github-update') {
          var uInfo = state.updateInfo || {};
          app.confirm(
            t('确认在线热升级'),
            t('将从 GitHub Releases 自动拉取 v{$lat} 安装包并在线覆盖更新（保留现有在投数据与配置），确认继续吗？', { lat: uInfo.latest_version || '' }),
            async function () {
              el.disabled = true;
              el.textContent = t('正在拉取安装包…');
              try {
                var pkg = await app.api('fetch_update_package');
                var bin = window.atob(pkg.base64);
                var bytes = new Uint8Array(bin.length);
                for (var i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
                var file = new File([bytes], pkg.file_name, { type: 'application/octet-stream' });
                var form = new FormData();
                form.append('module_file', file);

                el.textContent = t('正在热更新模块…');
                var adminBase = ((window.ls && window.ls.admin_path) || '/admin').replace(/\/$/, '');
                var uploadRes = await new Promise(function (resolve) {
                  var xhr = new XMLHttpRequest();
                  xhr.open('POST', adminBase + '/api/Module/Upload');
                  if (window.LS && LS.i18n && typeof LS.i18n.setHeaders === 'function') LS.i18n.setHeaders(xhr);
                  xhr.timeout = 180000;
                  xhr.onload = function () {
                    var parsed = null;
                    try { parsed = JSON.parse(xhr.responseText); } catch (_) {}
                    resolve({ status: xhr.status, body: parsed });
                  };
                  xhr.onerror = function () { resolve({ status: 0, body: null }); };
                  xhr.send(form);
                });

                if (uploadRes.status >= 200 && uploadRes.status < 300 && uploadRes.body && uploadRes.body.code === 1) {
                  app.toast(t('已在线升级至 v{$ver}，正在刷新工作台…', { ver: pkg.version }));
                  setTimeout(function () { location.reload(); }, 900);
                } else {
                  // Redirect to /admin module page where AdminX session & DPoP live natively
                  window.location.href = adminBase + '#page=modpage-usdfan-pc-page-ad-center&autoupdate=1';
                }
              } catch (err) {
                if (el.isConnected) {
                  el.disabled = false;
                  el.textContent = t('重试在线升级');
                }
                app.error(err);
              }
            }
          );
          return;
        }
        if (action === 'unban-uid') {
          var uid = el.dataset.uid;
          app.confirm(
            t('解除黑名单'),
            t('确认解除 UID #{$uid} 的广告黑名单限制吗？（原先已下架的旧广告不会自动恢复上线）', { uid: uid }),
            async function () {
              await app.api('unban_user', { target_user_id: uid });
              app.toast(t('已解除该用户的黑名单限制'));
              await load();
            }
          );
        }
      },
      change: async function (ev) {
        var el = ev.target;
        if (el.dataset.action === 'toggle-renew') {
          el.disabled = true;
          try {
            await app.api('placement_action', {
              campaign_id: el.dataset.cid,
              platform: el.dataset.platform,
              op: el.checked ? 'auto_renew_on' : 'auto_renew_off'
            });
            app.toast(el.checked ? t('已开启 24h 自动续投') : t('已关闭自动续投，本轮到期后将自动停投'));
          } catch (err) {
            el.checked = !el.checked;
            app.error(err);
          } finally {
            el.disabled = false;
          }
        }
      },
      submit: async function (ev) {
        var form = ev.target;
        var kind = form.dataset.form;
        if (kind === 'campaign-filter') {
          state.keyword = form.elements.keyword.value.trim();
          if (form.elements.platform) state.platform = form.elements.platform.value;
          state.page = 1;
          return load();
        }
        if (kind === 'blacklist-filter') {
          state.keyword = form.elements.keyword.value.trim();
          state.page = 1;
          return load();
        }
        if (kind === 'logs-filter') {
          state.logAction = form.elements.log_action.value;
          state.page = 1;
          return load();
        }
        if (kind === 'save-config') {
          if (!form.reportValidity()) return;
          await app.api('save_config', {
            currency: form.elements.currency.value,
            pc_enabled: form.elements.pc_enabled.checked ? '1' : '0',
            mobile_enabled: form.elements.mobile_enabled.checked ? '1' : '0',
            pc_min_budget: form.elements.pc_min_budget.value,
            mobile_min_budget: form.elements.mobile_min_budget.value,
            feed_interval: form.elements.feed_interval.value,
            feed_max: form.elements.feed_max.value,
            max_image_mb: form.elements.max_image_mb.value
          });
          app.toast(t('版位与底价配置已保存'));
          return app.reload();
        }
      }
    };
  };
})(window);
