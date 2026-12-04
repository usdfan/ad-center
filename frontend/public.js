(function (window) {
  'use strict';

  window.UsdfanAdPublic = function (app) {
    var e = app.esc;
    var t = app.t;
    var market = (app.data && app.data.market) || {};
    var slots = market.slots || {};
    var pcSlot = slots.pc || { enabled: true, min_budget: '10.00', active_count: 0, active_bids: [] };
    var mbSlot = slots.mobile || { enabled: true, min_budget: '10.00', active_count: 0, active_bids: [] };

    var state = {
      pcChecked: Boolean(pcSlot.enabled),
      mbChecked: Boolean(mbSlot.enabled),
      pcBudget: pcSlot.min_budget || '10.00',
      mbBudget: mbSlot.min_budget || '10.00',
      previewSide: pcSlot.enabled ? 'pc' : 'mobile',
      submitting: false,
      requestKey: 'uad-' + Date.now().toString(36) + '-' + Math.random().toString(36).slice(2, 9),
      creative: {
        title: '',
        content: '',
        link_url: '',
        media_id: 0,
        media_url: ''
      }
    };
    var disposed = false;

    function syncMarketRefs() {
      market = (app.data && app.data.market) || {};
      slots = market.slots || {};
      pcSlot = slots.pc || pcSlot;
      mbSlot = slots.mobile || mbSlot;
      if (!pcSlot.enabled) state.pcChecked = false;
      if (!mbSlot.enabled) state.mbChecked = false;
    }

    function stepBeatUnits(topStr) {
      var dec = app.decimals();
      var u = app.parseUnits(topStr, dec);
      if (u == null) return null;
      return app.formatUnits(u + 1, dec);
    }

    function buildRankHint(slotInfo, checked, budgetRaw) {
      if (!slotInfo.enabled) {
        return '<p class="usdfan-ad-bid-hint usdfan-ad-muted">' + t('该版位当前暂未开放投放') + '</p>';
      }
      if (!checked) {
        return '<p class="usdfan-ad-bid-hint usdfan-ad-muted">' + t('未勾选此版位，不参与该端展示与计费') + '</p>';
      }
      var dec = app.decimals();
      var cname = app.currencyName();
      var minU = app.parseUnits(slotInfo.min_budget, dec) || 0;
      var curU = app.parseUnits(budgetRaw, dec);
      if (curU == null) {
        return '<p class="usdfan-ad-bid-hint usdfan-ad-text-warn">' +
          t('请输入有效金额（最多 {$dec} 位小数）', { dec: dec }) + '</p>';
      }
      if (curU < minU) {
        return '<p class="usdfan-ad-bid-hint usdfan-ad-text-warn">' +
          t('不能低于最低起投日预算 {$min} {$c}', { min: e(slotInfo.min_budget), c: e(cname) }) + '</p>';
      }
      var rank = app.predictRank(slotInfo.active_bids || [], curU, dec, null);
      if (rank === 1) {
        return '<p class="usdfan-ad-bid-hint usdfan-ad-rank-top">' +
          t('预计排第 1 名，占首屏第 1 个黄金推广位') + '</p>';
      }
      var beatTop = slotInfo.top_bid ? stepBeatUnits(slotInfo.top_bid) : null;
      return '<p class="usdfan-ad-bid-hint">' +
        t('预计排第 {$rank} 名', { rank: rank }) +
        (beatTop ? ' · ' + t('出 {$beat} {$c}/天 可直升第 1 名', { beat: e(beatTop), c: e(cname) }) : '') +
        '</p>';
    }

    function renderSlotRow(key, slotInfo, checked, budgetVal) {
      var cname = app.currencyName();
      var topText = slotInfo.top_bid
        ? t('当前榜一 {$top} {$c}/天', { top: e(slotInfo.top_bid), c: e(cname) })
        : t('当前暂无在投竞争，出底价即占第 1 名');

      return '<div class="usdfan-ad-slot-row' + (checked && slotInfo.enabled ? ' is-selected' : '') + (!slotInfo.enabled ? ' is-disabled' : '') + '" data-slot-card="' + key + '">' +
        '<div class="usdfan-ad-slot-row-head">' +
        '<label class="usdfan-ad-check-title">' +
        '<input type="checkbox" name="' + key + '_checked" value="1"' + (checked && slotInfo.enabled ? ' checked' : '') + (!slotInfo.enabled ? ' disabled' : '') + '>' +
        '<span>' + e(slotInfo.name || app.sideLabel(key)) + '</span>' +
        '</label>' +
        '<span class="usdfan-ad-slot-meta">' +
        t('起投 {$min} {$c}/天', { min: e(slotInfo.min_budget), c: e(cname) }) +
        ' · ' +
        t('在投 {$cnt} 条', { cnt: Number(slotInfo.active_count || 0) }) +
        '</span>' +
        '</div>' +
        '<p class="usdfan-ad-slot-submeta">' + topText + '</p>' +
        '<div class="usdfan-ad-bid-input-wrap">' +
        '<label class="usdfan-ad-bid-label" for="usdfan_bid_' + key + '">' + t('日预算出价') + '</label>' +
        '<div class="usdfan-ad-input-affix">' +
        '<input id="usdfan_bid_' + key + '" type="text" inputmode="decimal" name="' + key + '_budget" value="' + e(budgetVal) + '"' + (!checked || !slotInfo.enabled ? ' disabled' : '') + ' autocomplete="off">' +
        '<span>' + e(cname) + ' / ' + t('天') + '</span>' +
        '</div>' +
        '</div>' +
        '<div data-ua="rank-hint-' + key + '">' + buildRankHint(slotInfo, checked, budgetVal) + '</div>' +
        '</div>';
    }

    function computeCheckoutState() {
      var dec = app.decimals();
      var totalUnits = 0;
      var valid = true;
      var anySelected = false;
      var items = [];

      if (state.pcChecked && pcSlot.enabled) {
        anySelected = true;
        var pu = app.parseUnits(state.pcBudget, dec);
        var pMin = app.parseUnits(pcSlot.min_budget, dec) || 0;
        if (pu == null || pu < pMin) valid = false;
        else {
          totalUnits += pu;
          items.push({ label: t('PC 信息流日预算'), amount: app.formatUnits(pu, dec), rank: app.predictRank(pcSlot.active_bids || [], pu, dec, null) });
        }
      }

      if (state.mbChecked && mbSlot.enabled) {
        anySelected = true;
        var mu = app.parseUnits(state.mbBudget, dec);
        var mMin = app.parseUnits(mbSlot.min_budget, dec) || 0;
        if (mu == null || mu < mMin) valid = false;
        else {
          totalUnits += mu;
          items.push({ label: t('移动端信息流日预算'), amount: app.formatUnits(mu, dec), rank: app.predictRank(mbSlot.active_bids || [], mu, dec, null) });
        }
      }

      var viewer = (app.data && app.data.viewer) || {};
      var balanceUnits = app.parseUnits(viewer.balance || '0', dec) || 0;
      var shortage = viewer.id && anySelected && valid && balanceUnits < totalUnits;

      return {
        anySelected: anySelected,
        valid: valid,
        items: items,
        totalUnits: totalUnits,
        totalStr: app.formatUnits(totalUnits, dec),
        balanceUnits: balanceUnits,
        shortage: shortage
      };
    }

    function updateCheckoutBox() {
      var box = app.body && app.body.querySelector('[data-ua=checkout]');
      if (!box) return;
      var viewer = (app.data && app.data.viewer) || {};
      var blacklisted = viewer.blacklisted;
      var cname = app.currencyName();
      var calc = computeCheckoutState();

      var linesHtml = calc.items.length
        ? calc.items.map(function (it) {
            return '<div class="usdfan-ad-summary-row">' +
              '<dt>' + e(it.label) + ' <small>(' + t('预计第 {$r} 名', { r: it.rank }) + ')</small></dt>' +
              '<dd>' + app.money(it.amount, cname) + '</dd>' +
              '</div>';
          }).join('')
        : '<div class="usdfan-ad-summary-row"><dt>' + t('已选版位') + '</dt><dd>' + t('尚未勾选版位') + '</dd></div>';

      var actionHtml = '';
      if (!viewer.id) {
        actionHtml = '<button type="button" class="usdfan-ad-btn usdfan-ad-pay-btn" data-action="login">' + t('登录后立即投放') + '</button>';
      } else if (blacklisted) {
        actionHtml = '<button type="button" class="usdfan-ad-btn usdfan-ad-pay-btn" disabled>' + t('账号已被限制投放') + '</button>';
      } else if (calc.shortage) {
        actionHtml = '<button type="button" class="usdfan-ad-btn usdfan-ad-pay-btn" data-action="recharge">' +
          t('余额不足，先去充值 {$c}', { c: e(cname) }) + '</button>';
      } else {
        var disabled = !calc.anySelected || !calc.valid || state.submitting || !market.currency_ready;
        actionHtml = '<button type="submit" form="usdfan-ad-create-form" class="usdfan-ad-btn usdfan-ad-pay-btn"' + (disabled ? ' disabled' : '') + '>' +
          (state.submitting ? t('正在提交并上线…') : t('支付首日预算并立即上线')) +
          '</button>';
      }

      box.innerHTML =
        '<dl class="usdfan-ad-summary-list">' +
        linesHtml +
        '<div class="usdfan-ad-summary-row">' +
        '<dt>' + t('计费周期') + '</dt>' +
        '<dd>' + t('每满 24 小时滚动续扣') + '</dd>' +
        '</div>' +
        '</dl>' +
        '<div class="usdfan-ad-summary-total">' +
        '<span>' + t('首日应付合计') + '</span>' +
        '<strong>' + (calc.anySelected && calc.valid ? app.money(calc.totalStr, cname) : '-') + '</strong>' +
        '</div>' +
        (viewer.id ? '<p class="usdfan-ad-wallet-hint">' + t('钱包可用余额：{$bal}', { bal: app.money(viewer.balance || '0', cname) }) + '</p>' : '') +
        actionHtml +
        '<div class="usdfan-ad-checkout-foot">' +
        '<span>' + t('免人工审核，支付成功即刻按出价排位上线') + '</span>' +
        '<button type="button" class="usdfan-ad-link-btn" data-action="show-rules">' + t('竞价与扣费说明') + '</button>' +
        '</div>';
    }

    function updatePreviewBox() {
      var box = app.body && app.body.querySelector('[data-ua=live-preview]');
      if (box) {
        box.innerHTML = app.feedPreview(state.creative, state.previewSide);
      }
    }

    function render() {
      syncMarketRefs();
      var viewer = (app.data && app.data.viewer) || {};
      var banBanner = '';
      if (viewer.blacklisted) {
        banBanner =
          '<section class="usdfan-ad-alert usdfan-ad-alert-danger" role="alert">' +
          '<h2>' + t('当前账号已被永久限制使用广告中心') + '</h2>' +
          '<p>' + t('违规原因：{$reason}', { reason: e(viewer.blacklisted.reason || t('违反站点广告规范')) }) + '</p>' +
          '</section>';
      }

      if (!pcSlot.enabled && !mbSlot.enabled) {
        app.body.innerHTML = banBanner +
          '<section class="usdfan-ad-surface usdfan-ad-empty">' +
          '<h2>' + t('暂未开放信息流广告投放') + '</h2>' +
          '<p>' + t('管理员开启 PC 或移动端信息流版位后即可在此实时竞价投放。') + '</p>' +
          (viewer.is_admin ? '<button type="button" class="usdfan-ad-btn" data-action="nav-slots">' + t('前往开启版位') + '</button>' : '') +
          '</section>';
        return;
      }

      var maxMb = Number(market.max_image_mb || 10);

      app.body.innerHTML =
        banBanner +
        '<div class="usdfan-ad-create-grid">' +
        '<form id="usdfan-ad-create-form" class="usdfan-ad-create-main">' +
        '<section class="usdfan-ad-surface usdfan-ad-panel-block">' +
        '<div class="usdfan-ad-block-head">' +
        '<h2>' + t('选择版位与日预算竞价') + '</h2>' +
        '<p>' + t('出价越高排位越靠前，相同日预算按达成时间先到先得；两端预算独立计费。') + '</p>' +
        '</div>' +
        '<div class="usdfan-ad-slot-stack">' +
        renderSlotRow('pc', pcSlot, state.pcChecked, state.pcBudget) +
        renderSlotRow('mobile', mbSlot, state.mbChecked, state.mbBudget) +
        '</div>' +
        '</section>' +

        '<section class="usdfan-ad-surface usdfan-ad-panel-block">' +
        '<div class="usdfan-ad-block-head">' +
        '<h2>' + t('上传推广素材与文案') + '</h2>' +
        '<p>' + t('PC 与移动端信息流共用同一套图文内容，上线后仍可在“我的广告”随时更新素材。') + '</p>' +
        '</div>' +
        '<label class="usdfan-ad-field">' +
        '<span>' + t('广告标题') + '</span>' +
        '<input type="text" name="title" maxlength="80" value="' + e(state.creative.title) + '" placeholder="' + e(t('例如：香港实体 U 卡 0 开卡费极速下卡')) + '" required>' +
        '</label>' +
        '<div class="usdfan-ad-field">' +
        '<span>' + t('推广配图') + '</span>' +
        '<div class="usdfan-ad-upload-stage" data-action="pick-media" role="button" tabindex="0">' +
        (state.creative.media_url
          ? '<img src="' + e(state.creative.media_url) + '" alt="' + e(t('已选广告配图')) + '">'
          : '<i class="remix-icon ri-image-add-line" aria-hidden="true"></i><span>' + t('点击上传配图或从云相册选择') + '</span>') +
        '</div>' +
        '<div class="usdfan-ad-upload-bar">' +
        '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-secondary" data-action="pick-media">' +
        '<i class="remix-icon ri-upload-2-line" aria-hidden="true"></i><span>' + (state.creative.media_url ? t('更换图片') : t('选择图片')) + '</span></button>' +
        (state.creative.media_url ? '<button type="button" class="usdfan-ad-link-btn" data-action="clear-media">' + t('移除图片') + '</button>' : '') +
        '<span class="usdfan-ad-upload-spec">' + t('支持 JPG / PNG / GIF / WebP，单张不超过 {$mb} MB，建议横图 16:9 或 4:3', { mb: maxMb }) + '</span>' +
        '</div>' +
        '</div>' +
        '<label class="usdfan-ad-field">' +
        '<span>' + t('推广文案') + '</span>' +
        '<textarea name="content" rows="3" maxlength="500" placeholder="' + e(t('简明扼要介绍核心卖点与适用人群（选填，最多 500 字）')) + '">' + e(state.creative.content) + '</textarea>' +
        '</label>' +
        '<label class="usdfan-ad-field">' +
        '<span>' + t('落地页链接') + '</span>' +
        '<input type="url" name="link_url" value="' + e(state.creative.link_url) + '" placeholder="https://" required>' +
        '</label>' +
        '</section>' +
        '</form>' +

        '<aside class="usdfan-ad-create-side">' +
        '<section class="usdfan-ad-surface usdfan-ad-panel-block">' +
        '<div class="usdfan-ad-preview-head">' +
        '<h2>' + t('信息流展示预览') + '</h2>' +
        '<div class="usdfan-ad-segmented" role="tablist" aria-label="预览设备切换">' +
        '<button type="button" role="tab" aria-selected="' + (state.previewSide === 'pc') + '" data-action="preview-side" data-side="pc">PC</button>' +
        '<button type="button" role="tab" aria-selected="' + (state.previewSide === 'mobile') + '" data-action="preview-side" data-side="mobile">' + t('移动端') + '</button>' +
        '</div>' +
        '</div>' +
        '<div data-ua="live-preview"></div>' +
        '<div class="usdfan-ad-checkout-divider"></div>' +
        '<div data-ua="checkout"></div>' +
        '</section>' +
        '</aside>' +
        '</div>';

      updatePreviewBox();
      updateCheckoutBox();
    }

    function showRulesModal() {
      app.modal(
        t('竞价排位与 24h 自动扣费说明'),
        '<ol class="usdfan-ad-rules-list">' +
        '<li>' + t('实时竞价排位：PC 与移动端信息流各自按在投广告的当前日预算从高到低排序，第 1 名展示在首屏第 1 个黄金推广位；日预算相同时，更早达成该出价的广告排在前面。') + '</li>' +
        '<li>' + t('24 小时滚动扣费：提交时从论坛钱包扣除首日（24 小时）预算并立即上线；此后每满 24 小时自动续扣下一周期预算，余额不足时自动暂停并发通知提醒。') + '</li>' +
        '<li>' + t('随时停投与改价：可随时关闭“自动续投”或手动暂停展示，已扣除的当期 24 小时费用不按小时退还；在投期间加价按本轮剩余时长比例补扣差价并立即升排名，降价于下一轮续费生效。') + '</li>' +
        '<li>' + t('免审直投与黑名单机制：广告无需等待人工审核即可上线，支持随时更新图文素材；严禁投放欺诈、违法违规内容，一经发现立即下架名下全部广告、当期费用不退并永久拉黑账号。') + '</li>' +
        '</ol>'
      );
    }

    function submitCampaign() {
      if (state.submitting) return;
      var form = app.body.querySelector('#usdfan-ad-create-form');
      if (!form) return;
      if (!app.data.viewer.id) {
        app.login();
        return;
      }
      var calc = computeCheckoutState();
      if (!calc.anySelected) {
        app.error(new Error(t('请至少勾选一个投放版位')));
        return;
      }
      if (!calc.valid) {
        app.error(new Error(t('请检查各端日预算是否满足最低起投金额')));
        return;
      }
      if (calc.shortage) {
        app.openRecharge(function () { app.reload(); });
        return;
      }
      if (!form.reportValidity()) return;
      if (!state.creative.media_id) {
        app.error(new Error(t('请先上传推广配图')));
        return;
      }

      var cname = app.currencyName();
      state.submitting = true;
      updateCheckoutBox();

      app.confirm(
        t('确认支付并立即上线'),
        t('本次将从钱包扣除首日（24h）预算合计 {$total} {$c}，支付后免审立即按竞价排名上线，每满 24 小时自动续扣（可随时在“我的广告”关闭续投）。', {
          total: calc.totalStr,
          c: cname
        }),
        async function () {
          try {
            await app.api('create_campaign', {
              request_key: state.requestKey,
              title: state.creative.title,
              content: state.creative.content,
              link_url: state.creative.link_url,
              media_id: state.creative.media_id,
              pc_enabled: state.pcChecked && pcSlot.enabled ? '1' : '0',
              pc_budget: state.pcBudget,
              mobile_enabled: state.mbChecked && mbSlot.enabled ? '1' : '0',
              mobile_budget: state.mbBudget
            });
            app.toast(t('支付成功，广告已实时上线投放'));
            var fresh = await app.api('init');
            app.data = fresh;
            app.go('mine');
          } catch (err) {
            app.error(err);
          } finally {
            state.submitting = false;
            if (!disposed) updateCheckoutBox();
          }
        },
        function () {
          state.submitting = false;
          if (!disposed) updateCheckoutBox();
        }
      );
    }

    return {
      render: render,
      reload: render,
      dispose: function () {
        disposed = true;
      },
      click: function (action, el) {
        if (action === 'preview-side') {
          state.previewSide = el.dataset.side === 'mobile' ? 'mobile' : 'pc';
          app.body.querySelectorAll('[data-action=preview-side]').forEach(function (btn) {
            btn.setAttribute('aria-selected', String(btn.dataset.side === state.previewSide));
          });
          updatePreviewBox();
          return;
        }
        if (action === 'pick-media') {
          app.pickImage(el, function (picked) {
            if (disposed) return;
            state.creative.media_id = picked.media_id;
            state.creative.media_url = picked.url;
            render();
          });
          return;
        }
        if (action === 'clear-media') {
          state.creative.media_id = 0;
          state.creative.media_url = '';
          render();
          return;
        }
        if (action === 'recharge') {
          app.openRecharge(function () { app.reload(); });
          return;
        }
        if (action === 'show-rules') {
          showRulesModal();
        }
      },
      change: function (ev) {
        var el = ev.target;
        if (el.name === 'pc_checked') {
          state.pcChecked = el.checked;
          if (state.pcChecked) state.previewSide = 'pc';
          render();
        } else if (el.name === 'mobile_checked') {
          state.mbChecked = el.checked;
          if (state.mbChecked && !state.pcChecked) state.previewSide = 'mobile';
          render();
        }
      },
      input: function (ev) {
        var el = ev.target;
        if (el.name === 'pc_budget') {
          state.pcBudget = el.value;
          var hintPc = app.body.querySelector('[data-ua=rank-hint-pc]');
          if (hintPc) hintPc.innerHTML = buildRankHint(pcSlot, state.pcChecked, state.pcBudget);
          updateCheckoutBox();
          return;
        }
        if (el.name === 'mobile_budget') {
          state.mbBudget = el.value;
          var hintMb = app.body.querySelector('[data-ua=rank-hint-mobile]');
          if (hintMb) hintMb.innerHTML = buildRankHint(mbSlot, state.mbChecked, state.mbBudget);
          updateCheckoutBox();
          return;
        }
        if (['title', 'content', 'link_url'].includes(el.name)) {
          state.creative[el.name] = el.value;
          updatePreviewBox();
        }
      },
      submit: function (ev) {
        if (ev.target.id === 'usdfan-ad-create-form') {
          submitCampaign();
        }
      }
    };
  };
})(window);
