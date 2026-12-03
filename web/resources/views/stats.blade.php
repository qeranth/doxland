@use('App\View\AsciiChart')
@use('App\View\Format')
@use('App\View\ScrollBox')
@use('App\View\When')
@extends('layouts.site')
@php
    $dayValues = [];
    $dayLabels = [];
    foreach ($stats->days as $day) {
        $dayValues[] = max(0, $day['pastes']);
        $dayLabels[] = implode('', array_map(static fn (string $digit): string => $digit === '-' ? '-' : Format::digits((int) $digit), mb_str_split(mb_substr($day['day'], 5, 5))));
    }
    $dayChart = $dayValues === [] ? null : AsciiChart::columns(array_slice($dayValues, -AsciiChart::MAX_COLUMNS), AsciiChart::ticks(array_slice($dayLabels, -AsciiChart::MAX_COLUMNS)), Format::digits(...));
    $kindPeak = max([0, ...array_values($stats->kinds)]);
    $syntaxPeak = 0;
    foreach ($stats->syntaxes as $syntax) {
        $syntaxPeak = max($syntaxPeak, (int) $syntax['pastes']);
    }
    $totals = [
        'active_pastes' => $stats->activePastes,
        'public_pastes' => $stats->publicPastes,
        'pastes_last_24h' => $stats->pastesLast24h,
        'pastes_30d' => $stats->pastes30d,
        'collections' => $stats->collections,
        'accounts' => $stats->accounts,
    ];
@endphp

@section('title', __('public.stats.title'))

@section('content')
<div class="page">
<h2>{{ __('public.stats.title') }}</h2>
<p>{{ __('public.stats.intro') }}</p>
<p class="meta">{{ __('public.stats.computed', ['when' => When::relative($stats->computedAt)]) }}</p>
</div>
<h3 id="stats-days">{{ __('public.stats.days') }}</h3>
@if ($dayChart !== null)
<div class="chart"{{ ScrollBox::attrs() }}><pre dir="ltr" aria-hidden="true">{{ $dayChart }}</pre></div>
<div class="sr-only">
<table>
<caption>{{ __('public.stats.days') }}</caption>
<thead><tr><th scope="col">{{ __('public.stats.columns.day') }}</th><th scope="col">{{ __('public.stats.columns.pastes') }}</th></tr></thead>
<tbody>
@foreach ($stats->days as $day)
<tr><td><time datetime="{{ $day['day'] }}">{{ $day['day'] }}</time></td><td>{{ Format::number($day['pastes']) }}</td></tr>
@endforeach
</tbody>
</table>
</div>
<p class="hint">{{ __('public.stats.days_hint') }}</p>
@else
<p class="empty-box">{{ __('public.stats.no_days') }}</p>
@endif
<div class="chart-grid">
<section aria-labelledby="stats-kinds">
<h3 id="stats-kinds">{{ __('public.stats.kinds.title') }}</h3>
@if ($kindPeak > 0)
<x-table :caption="__('public.stats.kinds.title')" :scroll="true" class="stat-bars">
<tbody>
@foreach ($stats->kinds as $kindName => $kindCount)
@php([$fill, $track] = AsciiChart::bar($kindCount, $kindPeak))
<tr>
<th scope="row"><a href="{{ route('archive.kind', ['kind' => $kindName]) }}">{{ __('public.kinds.'.$kindName) }}</a></th>
<td class="num"><data value="{{ $kindCount }}">{{ Format::number($kindCount) }}</data></td>
<td class="bar" aria-hidden="true"><span class="bar-fill">{{ $fill }}</span><span class="bar-track">{{ $track }}</span></td>
</tr>
@endforeach
</tbody>
</x-table>
<p class="hint">{{ __('public.stats.kinds.hint') }}@if ($stats->kindsPending > 0) {{ trans_choice('public.stats.kinds.pending', $stats->kindsPending, ['count' => Format::number($stats->kindsPending)]) }}@endif</p>
@else
<p class="empty-box">{{ __('public.stats.kinds.none') }}</p>
@endif
</section>
<section aria-labelledby="stats-syntaxes">
<h3 id="stats-syntaxes">{{ __('public.stats.syntaxes') }}</h3>
@if ($stats->syntaxes !== [])
<x-table :caption="__('public.stats.syntaxes')" :scroll="true" class="stat-bars">
<tbody>
@foreach ($stats->syntaxes as $syntax)
@php([$fill, $track] = AsciiChart::bar((int) $syntax['pastes'], $syntaxPeak))
<tr>
<th scope="row"><bdi>{{ $syntax['name'] }}</bdi></th>
<td class="num"><data value="{{ (int) $syntax['pastes'] }}">{{ Format::number((int) $syntax['pastes']) }}</data></td>
<td class="bar" aria-hidden="true"><span class="bar-fill">{{ $fill }}</span><span class="bar-track">{{ $track }}</span></td>
</tr>
@endforeach
</tbody>
</x-table>
<p class="hint">{{ __('public.stats.syntaxes_hint') }}</p>
@else
<p class="empty-box">{{ __('public.stats.no_syntaxes') }}</p>
@endif
</section>
<section aria-labelledby="stats-totals">
<h3 id="stats-totals">{{ __('public.stats.totals') }}</h3>
<x-table :caption="__('public.stats.totals')" :scroll="true">
<tbody>
@foreach ($totals as $key => $value)
@if ($value !== null)
<tr><th scope="row">{{ __('public.stats.total.'.$key) }}</th><td class="num"><data value="{{ $value }}">{{ Format::number($value) }}</data></td></tr>
@endif
@endforeach
</tbody>
</x-table>
</section>
</div>
<p class="hint">{{ __('public.stats.privacy') }}</p>
@endsection
