(function (window) {
  'use strict';

  window.UsdfanAdStatistics = function (app) {
    var e = app.esc;
    var t = app.t;
    var dead = false;
    var seq = 0;
    var data = null;
    var chart = null;
    var params = new URLSearchParams(location.search);
    var metric = params.get('metric') || 'show';
    if (!['show', 'click', 'ctr'].includes(metric)) metric = 'show';

    function validateDates(form, report) {
      var start = form.elements.start;
      var end = form.elements.end;
      [start, end].forEach(function (inp) {
        var val = inp.value.trim();
        var bad = val && (!/^\d{4}-\d{2}-\d{2}$/.test(val) || (LS.datetime && LS.datetime.normalize && LS.datetime.normalize(val, 'date') !== val));
        inp.setCustomValidity(bad ? t('请输入有效日期 YYYY-MM-DD') : '');
      });
      if (start.value && end.value && !start.validationMessage && !end.validationMessage && end.value < start.value) {
        end.setCustomValidity(t('结束日期不能早于开始日期'));
      }
      return report ? form.reportValidity() : form.checkValidity();
    }

    function renderResults() {
      if (chart) { chart.destroy(); chart = null; }
      var box = app.body && app.body.querySelector('[data-ua=stat-results]');
      if (!box || !data) return;

      var numFmt = (LS.fmt && LS.fmt.number) ? function (n) { return LS.fmt.number(Number(n)); } : function (n) { return Number(n).toLocaleString('zh-CN'); };
      var totalShow = Number(data.show || 0);
      var totalClick = Number(data.click || 0);
      var ctrStr = totalShow > 0 ? (totalClick * 100 / totalShow).toFixed(2) + '%' : '-';

      box.innerHTML =
        '<dl class="usdfan-ad-kpi-grid">' +
        '<div><dt>' + t('总曝光次数') + '</dt><dd>' + e(numFmt(totalShow)) + '</dd></div>' +
        '<div><dt>' + t('总点击次数') + '</dt><dd>' + e(numFmt(totalClick)) + '</dd></div>' +
        '<div><dt>' + t('平均点击率 (CTR)') + '</dt><dd>' + e(ctrStr) + '</dd></div>' +
        '</dl>' +
        '<div class="usdfan-ad-stat-toolbar">' +
        '<div class="usdfan-ad-segmented" role="tablist" aria-label="指标切换">' +
        [['show', t('曝光趋势')], ['click', t('点击趋势')], ['ctr', t('点击率')]].map(function (m) {
          return '<button type="button" role="tab" aria-selected="' + (metric === m[0]) + '" data-action="stat-metric" data-metric="' + m[0] + '">' + e(m[1]) + '</button>';
        }).join('') +
        '</div>' +
        '<span class="usdfan-ad-muted">' + t('同一访客每自然分钟曝光去重；统计结果仅供效果分析，计费按 24h 日预算结算') + '</span>' +
        '</div>' +
        window.UsdfanAdChart.markup() +
        '<details class="usdfan-ad-stat-details">' +
        '<summary>' + t('展开每日/逐期明细（共 {$count} 期）', { count: (data.points || []).length }) + '</summary>' +
        '<div class="usdfan-ad-table-scroll">' +
        '<table class="usdfan-ad-table">' +
        '<thead><tr><th>' + t('日期 / 周期') + '</th><th>' + t('曝光次数') + '</th><th>' + t('点击次数') + '</th><th>' + t('点击率') + '</th></tr></thead>' +
        '<tbody>' +
        (data.points || []).map(function (p) {
          return '<tr><td>' + e(p.date) + '</td><td>' + e(numFmt(p.show)) + '</td><td>' + e(numFmt(p.click)) + '</td><td>' + (p.ctr == null ? '-' : Number(p.ctr).toFixed(2) + '%') + '</td></tr>';
        }).join('') +
        '</tbody></table></div></details>';

      var frame = box.querySelector('.usdfan-ad-chart-frame');
      if (frame) {
        chart = window.UsdfanAdChart.mount(frame, data, metric);
      }
    }

    async function load() {
      var curSeq = ++seq;
      var req = {
        grain: params.get('grain') || 'day',
        platform: params.get('platform') || 'all',
        scope: params.get('scope') || 'mine',
        campaign_id: params.get('campaign_id') || '0',
        start: params.get('start') || '',
        end: params.get('end') || '',
        keyword: params.get('keyword') || ''
      };
      var res = await app.api('statistics', req);
      if (dead || curSeq !== seq) return;
      data = res;

      var form = app.body.querySelector('form[data-form=statistics]');
      if (form) {
        form.elements.start.value = data.start;
        form.elements.end.value = data.end;
        var select = form.elements.campaign_id;
        select.innerHTML =
          '<option value="0">' + t('全部广告计划') + '</option>' +
          (data.campaigns || []).map(function (c) {
            return '<option value="' + c.id + '">#' + c.id + ' · ' + e(c.title) + '</option>';
          }).join('');
        select.value = String(data.campaign_id || 0);
        if (LS.ui && LS.ui.formEnhance) LS.ui.formEnhance.render(form);
      }
      renderResults();
    }

    async function render() {
      var isAdmin = Boolean(app.data && app.data.viewer && app.data.viewer.is_admin);
      app.body.innerHTML =
        '<section class="usdfan-ad-surface usdfan-ad-panel-block">' +
        '<div class="usdfan-ad-section-bar">' +
        '<div><h2>' + t('投放数据统计') + '</h2><p>' + t('按端与时间粒度追踪信息流广告的真实曝光、点击与转化表现。') + '</p></div>' +
        '<button type="button" class="usdfan-ad-btn usdfan-ad-btn-secondary" data-action="stat-refresh"><i class="remix-icon ri-refresh-line" aria-hidden="true"></i><span>' + t('刷新数据') + '</span></button>' +
        '</div>' +
        '<form data-form="statistics" class="usdfan-ad-stat-filters">' +
        (isAdmin
          ? '<label class="usdfan-ad-field"><span>' + t('数据范围') + '</span><select class="ls-ui-render" name="scope"><option value="mine">' + t('仅看我的广告') + '</option><option value="all">' + t('全站所有广告') + '</option></select></label>'
          : '') +
        '<label class="usdfan-ad-field"><span>' + t('展示端') + '</span><select class="ls-ui-render" name="platform"><option value="all">' + t('全部端 (PC + 移动)') + '</option><option value="pc">' + t('PC 信息流') + '</option><option value="mobile">' + t('移动端信息流') + '</option></select></label>' +
        '<label class="usdfan-ad-field"><span>' + t('汇总粒度') + '</span><select class="ls-ui-render" name="grain"><option value="day">' + t('按日') + '</option><option value="week">' + t('按周') + '</option><option value="month">' + t('按月') + '</option></select></label>' +
        '<label class="usdfan-ad-field"><span>' + t('开始日期') + '</span><input type="text" data-ls-datetime="date" name="start" required pattern="[0-9]{4}-[0-9]{2}-[0-9]{2}"></label>' +
        '<label class="usdfan-ad-field"><span>' + t('结束日期') + '</span><input type="text" data-ls-datetime="date" name="end" required pattern="[0-9]{4}-[0-9]{2}-[0-9]{2}"></label>' +
        '<label class="usdfan-ad-field"><span>' + t('筛选广告计划') + '</span><select class="ls-ui-render" name="campaign_id"><option value="0">' + t('全部广告计划') + '</option></select></label>' +
        '<label class="usdfan-ad-field"><span>' + t('标题关键词') + '</span><input type="text" name="keyword" maxlength="80" placeholder="' + e(t('搜索广告标题')) + '"></label>' +
        '<div class="usdfan-ad-filter-submit"><button type="submit" class="usdfan-ad-btn">' + t('查询报表') + '</button></div>' +
        '</form>' +
        '<div data-ua="stat-results" aria-live="polite"><div class="usdfan-ad-empty">' + t('正在加载统计数据…') + '</div></div>' +
        '</section>';

      var form = app.body.querySelector('form[data-form=statistics]');
      ['scope', 'platform', 'grain', 'keyword'].forEach(function (k) {
        if (params.has(k) && form.elements[k]) form.elements[k].value = params.get(k);
      });
      await load();
    }

    function syncUrl() {
      var qs = params.toString();
      history.pushState({ usdfanAdCenter: true }, '', location.pathname + (qs ? '?' + qs : ''));
    }

    return {
      render: render,
      reload: load,
      dispose: function () {
        if (window.LS && LS.datetime && LS.datetime.close) LS.datetime.close();
        dead = true;
        seq++;
        if (chart) { chart.destroy(); chart = null; }
      },
      click: function (action, el) {
        if (action === 'stat-refresh') return load();
        if (action === 'stat-metric') {
          metric = el.dataset.metric;
          params.set('metric', metric);
          syncUrl();
          renderResults();
        }
      },
      input: function (ev) {
        if (ev.target.matches('input[data-ls-datetime]')) validateDates(ev.target.form, false);
      },
      change: function (ev) {
        if (ev.target.matches('input[data-ls-datetime]')) validateDates(ev.target.form, false);
      },
      submit: function (ev) {
        if (ev.target.dataset.form !== 'statistics') return;
        var form = ev.target;
        if (!validateDates(form, true)) return;
        if (window.LS && LS.datetime && LS.datetime.close) LS.datetime.close();
        ['scope', 'platform', 'grain', 'start', 'end', 'campaign_id', 'keyword'].forEach(function (k) {
          if (form.elements[k]) params.set(k, form.elements[k].value);
        });
        syncUrl();
        return load();
      }
    };
  };
})(window);
