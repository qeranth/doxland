@use('App\View\Format')
@use('App\View\Money')
@use('App\View\Networks')
@extends('layouts.site')

@section('title', __('admin.payments.health.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $bad = ['degraded', 'lagging', 'down', 'stale', 'disagree', 'depeg', 'mac_mismatch', 'pin_mismatch', 'pin_missing'];
    $stateTag = static fn (string $state): string => in_array($state, $bad, true) ? 'tag-danger' : ($state === 'disabled' ? 'meta' : 'notice-ok');
    $number = static fn (?int $value): string => $value === null ? '-' : (string) $value;
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'health'])
<h3>{{ __('admin.payments.health.title') }}</h3>

<h3>{{ __('admin.payments.health.watchers') }}</h3>
@if ($health->watchers !== [])
<x-table :rows="count($health->watchers)" :caption="__('admin.payments.health.watchers')" class="stack">
<thead>
<tr>
<th scope="col">{{ __('admin.payments.columns.network') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.state') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.columns.head') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.columns.finalized') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.columns.lag') }}</th>
<th scope="col">{{ __('admin.payments.columns.endpoints') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.last_ok') }}</th>
</tr>
</thead>
<tbody>
@foreach ($health->watchers as $watcher)
<tr>
<td class="nowrap" data-label="{{ __('admin.payments.columns.network') }}"><span class="v">{{ Networks::name($watcher->network) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.state') }}"><span class="v"><span class="{{ $stateTag($watcher->state) }}">[&nbsp;{{ __('admin.payments.watcher_states.'.$watcher->state) }}&nbsp;]</span></span></td>
<td class="num" data-label="{{ __('admin.payments.columns.head') }}"><span class="v" dir="ltr">{{ $number($watcher->head) }}</span></td>
<td class="num" data-label="{{ __('admin.payments.columns.finalized') }}"><span class="v" dir="ltr">{{ $number($watcher->finalized) }}</span></td>
<td class="num" data-label="{{ __('admin.payments.columns.lag') }}"><span class="v">{{ $number($watcher->lag) }}</span></td>
<td data-label="{{ __('admin.payments.columns.endpoints') }}"><span class="v">@foreach ($watcher->endpoints as $endpoint)<span class="nowrap"><code>{{ $endpoint->name }}</code> <span class="{{ $stateTag($endpoint->state) }}">{{ __('admin.payments.endpoint_states.'.$endpoint->state) }}</span>@if ($endpoint->lastError !== null) <span class="meta">(<code>{{ $endpoint->lastError }}</code>)</span>@endif</span>{{ $loop->last ? '' : ' / ' }}@endforeach</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.last_ok') }}"><span class="v">@if ($watcher->lastOkAt !== null)<time datetime="{{ Format::iso($watcher->lastOkAt) }}" title="{{ Format::timeUtc($watcher->lastOkAt) }}">{{ Format::time($watcher->lastOkAt) }}</time>@else<span class="meta">{{ __('admin.common.never') }}</span>@endif @if ($watcher->lastError !== null)<span class="tag-danger"><code>{{ $watcher->lastError }}</code></span>@endif</span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.payments.health.no_watchers') }}</p>
@endif

<h3>{{ __('admin.payments.health.oracle') }}</h3>
@if ($health->oracle !== [])
<x-table :rows="count($health->oracle)" :caption="__('admin.payments.health.oracle')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.payments.columns.asset') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.state') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.columns.median') }}</th>
<th scope="col">{{ __('admin.payments.columns.sources') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.columns.spread') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.computed') }}</th>
</tr>
</thead>
<tbody>
@foreach ($health->oracle as $rate)
@php($accepted = count(array_filter($rate->sources, static fn (object $source): bool => $source->accepted)))
<tr>
<td class="nowrap" data-label="{{ __('admin.payments.columns.asset') }}"><span class="v" dir="ltr">{{ Networks::asset($rate->asset) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.state') }}"><span class="v"><span class="{{ $stateTag($rate->state) }}">[&nbsp;{{ __('admin.payments.oracle_states.'.$rate->state) }}&nbsp;]</span></span></td>
<td class="num" data-label="{{ __('admin.payments.columns.median') }}"><span class="v" dir="ltr">{{ $rate->medianE8 !== null ? '$'.Money::e8($rate->medianE8) : '-' }}</span></td>
<td data-label="{{ __('admin.payments.columns.sources') }}"><span class="v">{{ __('admin.payments.health.accepted', ['accepted' => Format::number($accepted), 'total' => Format::number(count($rate->sources))]) }} @foreach ($rate->sources as $source)<span @class(['nowrap', 'meta' => $source->accepted, 'tag-danger' => ! $source->accepted])><code>{{ $source->source }}</code> {{ trans_choice('admin.payments.seconds_ago', $source->ageSeconds, ['count' => Format::number($source->ageSeconds)]) }}</span>{{ $loop->last ? '' : ' · ' }}@endforeach</span></td>
<td class="num" data-label="{{ __('admin.payments.columns.spread') }}"><span class="v" dir="ltr">{{ $rate->dispersionBps !== null ? Money::bps($rate->dispersionBps) : '-' }}</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.computed') }}"><span class="v">@if ($rate->computedAt !== null)<time datetime="{{ Format::iso($rate->computedAt) }}" title="{{ Format::timeUtc($rate->computedAt) }}">{{ Format::time($rate->computedAt) }}</time>@else<span class="meta">-</span>@endif</span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.payments.health.no_oracle') }}</p>
@endif

<h3>{{ __('admin.payments.health.integrity') }}</h3>
@include('admin.payments.partials.networks', ['networks' => $health->networks, 'compact' => true])

<h3>{{ __('admin.payments.health.outbox') }}</h3>
<ul class="list">
@foreach (['core', 'tgbot'] as $target)
@php($counts = $health->outbox[$target] ?? ['pending' => 0, 'dead' => 0])
<li>{{ __('admin.payments.health.outbox_line', ['target' => __('admin.payments.health.targets.'.$target), 'count' => Format::number($counts['pending'])]) }}@if ($counts['dead'] > 0) · <span class="tag-danger">[&nbsp;{{ trans_choice('admin.payments.dead', $counts['dead'], ['count' => Format::number($counts['dead'])]) }}&nbsp;]</span>@endif</li>
@endforeach
</ul>

<h3>{{ __('admin.payments.health.invariants') }}</h3>
<p class="status-line">@include('admin.payments.partials.invariants', ['invariants' => $health->invariants])</p>
<form method="post" action="{{ url('/admin/payments/ledger/verify') }}" class="pform">
@csrf
<div class="acts"><x-button>{{ __('admin.payments.invariants.run') }}</x-button><span class="status">{{ __('admin.common.reauth_hint') }}</span></div>
</form>

<h3>{{ __('admin.payments.health.bot') }}</h3>
@if ($bot === null)
<p><span class="tag-danger">[&nbsp;{{ __('admin.payments.bot.unreachable') }}&nbsp;]</span> {{ __('admin.payments.bot.unreachable_hint') }}</p>
@else
<x-table :caption="__('admin.payments.health.bot')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.payments.bot.mode') }}</th><td>{{ __('admin.payments.bot.modes.'.$bot->mode) }} @if ($bot->lastUpdateAt !== null)<span class="meta">· {{ Format::rich('admin.payments.bot.last_update', ['time' => Format::timeTag($bot->lastUpdateAt)]) }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.payments.bot.updates') }}</th><td>{{ __('admin.payments.bot.lanes', ['payment' => Format::number($bot->updatesPending->payment), 'interactive' => Format::number($bot->updatesPending->interactive), 'background' => Format::number($bot->updatesPending->background)]) }}</td></tr>
<tr><th scope="row">{{ __('admin.payments.bot.ops') }}</th><td>{{ __('admin.payments.bot.scopes', ['channel' => Format::number($bot->opsPending->channel), 'private' => Format::number($bot->opsPending->private), 'probe' => Format::number($bot->opsPending->probe)]) }}</td></tr>
<tr><th scope="row">{{ __('admin.payments.bot.channel') }}</th><td>@if ($bot->channel->rightsOk)<span class="notice-ok">[&nbsp;{{ __('admin.payments.bot.rights_ok') }}&nbsp;]</span>@else<span class="tag-danger">[&nbsp;{{ __('admin.payments.bot.rights_missing') }}&nbsp;]</span>@endif @if ($bot->channel->pausedUntil !== null)<span class="tag-danger">{{ Format::rich('admin.payments.bot.paused_until', ['time' => Format::timeTag($bot->channel->pausedUntil)]) }}</span>@endif <span class="meta">· {{ trans_choice('admin.payments.bot.queued', $bot->channel->queued, ['count' => Format::number($bot->channel->queued)]) }}@if ($bot->channel->lastPostAt !== null) · {{ Format::rich('admin.payments.bot.last_post', ['time' => Format::timeTag($bot->channel->lastPostAt)]) }}@endif</span></td></tr>
<tr><th scope="row">{{ __('admin.payments.bot.feed') }}</th><td>@if ($bot->feed->lagSeconds !== null){{ trans_choice('admin.payments.bot.feed_lag', $bot->feed->lagSeconds, ['count' => Format::number($bot->feed->lagSeconds)]) }}@else<span class="meta">{{ __('admin.payments.bot.feed_idle') }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.payments.bot.switches') }}</th><td>{{ __('admin.payments.bot.switch_line', ['announce' => __('admin.payments.switch_states.'.($bot->announce->enabled ? 'on' : 'off')), 'stars' => __('admin.payments.switch_states.'.($bot->stars->enabled ? 'on' : 'off'))]) }}</td></tr>
</tbody>
</x-table>
@endif
</div>
@endsection
