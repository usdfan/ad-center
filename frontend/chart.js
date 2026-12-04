(function (window, document) {
  'use strict';

  var MARKUP =
    '<div class="usdfan-ad-chart-frame">' +
    '<canvas class="usdfan-ad-statistics-chart" tabindex="0" role="img" aria-label="趋势折线图，可使用左右方向键切换日期"></canvas>' +
    '<div class="usdfan-ad-chart-tooltip" role="tooltip" hidden></div>' +
    '</div>';

  window.UsdfanAdChart = {
    markup: function () {
      return MARKUP;
    },
    mount: function (host, data, metric) {
      var canvas = host.querySelector('canvas');
      var tip = host.querySelector('[role=tooltip]');
      var ctx = canvas.getContext('2d');
      var points = data.points || [];
      var active = -1;
      var frame = 0;
      var closed = false;
      var width = 0;
      var height = 300;
      var left = 60;
      var right = 24;
      var top = 22;
      var bottom = 38;
      var palette = {};

      var numberFmt = new Intl.NumberFormat('zh-CN');
      var rateFmt = new Intl.NumberFormat('zh-CN', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
      var finite = function (v) { return v !== null && v !== undefined && Number.isFinite(Number(v)); };
      var values = points.map(function (p) { return finite(p[metric]) ? Number(p[metric]) : null; });
      var rawMax = Math.max.apply(null, [0].concat(values.filter(finite)));
      var target = Math.max(metric === 'ctr' ? 0.01 : 1, rawMax / 4);
      var power = Math.pow(10, Math.floor(Math.log10(target)));
      var step = [1, 2, 5, 10].map(function (n) { return n * power; }).find(function (n) { return n >= target; }) || 1;
      var max = step * 4;

      function x(index) {
        return left + (points.length === 1 ? (width - left - right) / 2 : index * (width - left - right) / Math.max(1, points.length - 1));
      }
      function y(value) {
        return top + (height - top - bottom) * (1 - value / max);
      }
      function readColors() {
        var probe = document.createElement('span');
        probe.hidden = true;
        host.appendChild(probe);
        [
          ['primary', 'var(--ls-primary, #2563eb)'],
          ['border', 'var(--ls-border, #e2e8f0)'],
          ['muted', 'var(--ls-text-secondary, #64748b)'],
          ['card', 'var(--ls-card-bg, #ffffff)']
        ].forEach(function (pair) {
          probe.style.color = pair[1];
          palette[pair[0]] = getComputedStyle(probe).color;
        });
        probe.remove();
      }

      function ymd(d) {
        return d.getUTCFullYear() + '-' + String(d.getUTCMonth() + 1).padStart(2, '0') + '-' + String(d.getUTCDate()).padStart(2, '0');
      }
      function fmtDay(v) {
        return (window.LS && LS.fmt && typeof LS.fmt.dateTime === 'function')
          ? LS.fmt.dateTime(v, 'date', { length: 'numeric' })
          : v;
      }
      function periodLabel(point) {
        if (data.grain === 'day') return fmtDay(point.date);
        var end = new Date(point.date + 'T00:00:00Z');
        if (data.grain === 'week') end.setUTCDate(end.getUTCDate() + 6);
        else { end.setUTCMonth(end.getUTCMonth() + 1); end.setUTCDate(0); }
        var last = ymd(end);
        var s = point.date < data.start ? data.start : point.date;
        var e = last > data.end ? data.end : last;
        return fmtDay(s) + ' ~ ' + fmtDay(e);
      }

      function renderTooltip() {
        if (active < 0 || !points[active]) {
          tip.hidden = true;
          return;
        }
        var p = points[active];
        tip.replaceChildren();
        var title = document.createElement('div');
        title.className = 'usdfan-ad-chart-tooltip-date';
        title.textContent = periodLabel(p);
        tip.appendChild(title);

        [
          ['曝光次数', numberFmt.format(p.show)],
          ['点击次数', numberFmt.format(p.click)],
          ['点击率', finite(p.ctr) ? rateFmt.format(p.ctr) + '%' : '-']
        ].forEach(function (item) {
          var row = document.createElement('div');
          var label = document.createElement('span');
          var val = document.createElement('span');
          row.className = 'usdfan-ad-chart-tooltip-row';
          label.textContent = item[0];
          val.textContent = item[1];
          row.appendChild(label);
          row.appendChild(val);
          tip.appendChild(row);
        });
        tip.hidden = false;
        var anchor = x(active);
        var valNow = values[active];
        var yy = valNow === null ? top : y(valNow);
        var leftPos = anchor + 16 + tip.offsetWidth > width ? anchor - tip.offsetWidth - 16 : anchor + 16;
        tip.style.left = Math.max(8, Math.min(width - tip.offsetWidth - 8, leftPos)) + 'px';
        tip.style.top = Math.max(8, Math.min(height - tip.offsetHeight - 8, yy + 12)) + 'px';
      }

      function draw() {
        frame = 0;
        if (closed || !ctx) return;
        var rect = canvas.getBoundingClientRect();
        width = rect.width;
        height = rect.height || 300;
        if (width <= 0 || height <= 0) return;
        var ratio = window.devicePixelRatio || 1;
        var w = Math.round(width * ratio);
        var h = Math.round(height * ratio);
        if (canvas.width !== w || canvas.height !== h) {
          canvas.width = w;
          canvas.height = h;
        }
        ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
        ctx.clearRect(0, 0, width, height);
        ctx.font = '12px ' + getComputedStyle(canvas).fontFamily;
        ctx.textBaseline = 'middle';
        ctx.textAlign = 'right';
        ctx.lineWidth = 1;

        for (var tick = 0; tick <= 4; tick++) {
          var v = tick * step;
          var yy = y(v);
          ctx.strokeStyle = palette.border;
          ctx.beginPath();
          ctx.moveTo(left, Math.round(yy) + 0.5);
          ctx.lineTo(width - right, Math.round(yy) + 0.5);
          ctx.stroke();
          ctx.fillStyle = palette.muted;
          ctx.fillText(
            metric === 'ctr'
              ? new Intl.NumberFormat('zh-CN', { maximumSignificantDigits: 3 }).format(v) + '%'
              : numberFmt.format(v),
            left - 10,
            yy
          );
        }

        if (points.length > 0) {
          ctx.textAlign = 'center';
          var count = Math.min(points.length, Math.max(2, Math.min(8, Math.floor((width - left - right) / 90))));
          var sameYear = points[0].date.slice(0, 4) === points[points.length - 1].date.slice(0, 4);
          for (var i = 0; i < count; i++) {
            var idx = count === 1 ? 0 : Math.round(i * (points.length - 1) / (count - 1));
            ctx.fillText(points[idx].date.slice(sameYear ? 5 : 2), x(idx), height - 16);
          }
        }

        ctx.strokeStyle = palette.primary;
        ctx.lineWidth = 2;
        ctx.beginPath();
        var started = false;
        values.forEach(function (val, idx) {
          if (val === null) { started = false; return; }
          if (started) ctx.lineTo(x(idx), y(val));
          else ctx.moveTo(x(idx), y(val));
          started = true;
        });
        ctx.stroke();

        if (points.length <= 60) {
          ctx.fillStyle = palette.primary;
          values.forEach(function (val, idx) {
            if (val === null) return;
            ctx.beginPath();
            ctx.arc(x(idx), y(val), 2.5, 0, Math.PI * 2);
            ctx.fill();
          });
        }

        if (!values.some(finite)) {
          ctx.textAlign = 'center';
          ctx.fillStyle = palette.muted;
          ctx.fillText(points.length ? '所选周期内暂无曝光数据' : '暂无统计数据', left + (width - left - right) / 2, top + (height - top - bottom) / 2);
        }

        if (active >= 0 && points[active]) {
          ctx.strokeStyle = palette.muted;
          ctx.lineWidth = 1;
          ctx.setLineDash([4, 4]);
          ctx.beginPath();
          ctx.moveTo(x(active), top);
          ctx.lineTo(x(active), height - bottom);
          ctx.stroke();
          ctx.setLineDash([]);
          if (values[active] !== null) {
            ctx.beginPath();
            ctx.arc(x(active), y(values[active]), 5, 0, Math.PI * 2);
            ctx.fillStyle = palette.card;
            ctx.fill();
            ctx.strokeStyle = palette.primary;
            ctx.lineWidth = 2;
            ctx.stroke();
          }
        }
        renderTooltip();
      }

      function schedule() {
        if (!closed && !frame) frame = requestAnimationFrame(draw);
      }
      function select(idx) {
        if (idx === active) return;
        active = idx;
        schedule();
      }
      function onPointer(ev) {
        var rect = canvas.getBoundingClientRect();
        var xx = ev.clientX - rect.left;
        var yy = ev.clientY - rect.top;
        if (!points.length || xx < left || xx > width - right || yy < top || yy > height - bottom) {
          select(-1);
          return;
        }
        select(points.length === 1 ? 0 : Math.max(0, Math.min(points.length - 1, Math.round((xx - left) / (width - left - right) * (points.length - 1)))));
      }
      function onLeave() { select(-1); }
      function onFocus() { if (points.length && active < 0) select(0); }
      function onKey(ev) {
        if (!points.length) return;
        var idx = active < 0 ? 0 : active;
        if (ev.key === 'ArrowRight') idx++;
        else if (ev.key === 'ArrowLeft') idx--;
        else if (ev.key === 'Home') idx = 0;
        else if (ev.key === 'End') idx = points.length - 1;
        else return;
        ev.preventDefault();
        select(Math.max(0, Math.min(points.length - 1, idx)));
      }
      function onTheme() { readColors(); schedule(); }

      canvas.addEventListener('pointermove', onPointer);
      canvas.addEventListener('pointerdown', onPointer);
      canvas.addEventListener('pointerleave', onLeave);
      canvas.addEventListener('focus', onFocus);
      canvas.addEventListener('blur', onLeave);
      canvas.addEventListener('keydown', onKey);
      window.addEventListener('resize', schedule);

      var ro = new ResizeObserver(schedule);
      ro.observe(host);
      var mo = new MutationObserver(onTheme);
      mo.observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'style', 'data-theme'] });

      readColors();
      schedule();

      return {
        destroy: function () {
          closed = true;
          cancelAnimationFrame(frame);
          ro.disconnect();
          mo.disconnect();
          window.removeEventListener('resize', schedule);
          canvas.removeEventListener('pointermove', onPointer);
          canvas.removeEventListener('pointerdown', onPointer);
          canvas.removeEventListener('pointerleave', onLeave);
          canvas.removeEventListener('focus', onFocus);
          canvas.removeEventListener('blur', onLeave);
          canvas.removeEventListener('keydown', onKey);
          tip.hidden = true;
        }
      };
    }
  };
})(window, document);
