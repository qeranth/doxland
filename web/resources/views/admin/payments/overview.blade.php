@use('App\View\Format')
@use('App\View\Money')
@extends('layouts.site')

@section('title', __('admin.payments.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $periods = ['today', '7d', '30d'];
    $methods = ['crypto', 'credit', 'stars'];
    $invariants = $overview->invariants;
    $reviewAge = $overview->reviewOldestAt !== null ? max(0, intdiv(now()->getTimestamp() - $overview->reviewOldestAt->getTimestamp(), 60)) : null;
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'overview'])
<h3>{{ __('admin.payments.title') }}</h3>
<p class="meta">{{ __('admin.payments.switches', ['crypto' => __('admin.payments.switch_states.'.($overview->cryptoEnabled ? 'on' : 'off')), 'stars' => __('admin.payments.switch_states.'.($overview->starsEnabled ? 'on' : 'off'))]) }}</p>
@if ($overview->paused)
<x-notice type="error">{{ __('admin.payments.invariants.paused_notice') }} <a href="{{ url('/admin/payments/health') }}">[&nbsp;{{ __('admin.payments.nav.health') }}&nbsp;]</a></x-notice>
@endif
<h3>{{ __('admin.payments.revenue') }}</h3>
<x-table :caption="__('admin.payments.revenue')" class="stack">
<thead>
<tr>
<th scope="col">{{ __('admin.payments.columns.period') }}</th>
@foreach ($methods as $method)
<th scope="col" class="num">{{ __('admin.payments.methods.'.$method) }}</th>
@endforeach
</tr>
</thead>
<tbody>
@foreach ($periods as $period)
<tr>
<td data-label="{{ __('admin.payments.columns.period') }}"><span class="v">{{ __('admin.payments.periods.'.$period) }}</span></td>
@foreach ($methods as $method)
@php($value = $overview->revenue[$period][$method] ?? 0)
<td class="num nowrap" data-label="{{ __('admin.payments.methods.'.$method) }}"><span class="v"><bdi>{{ $method === 'stars' ? Money::stars($value) : Money::usd($value) }}</bdi></span></td>
@endforeach
</tr>
@endforeach
<tr>
<td data-label="{{ __('admin.payments.columns.period') }}"><span class="v">{{ __('admin.payments.counts.refunds') }}</span></td>
<td class="num nowrap" data-label="{{ __('admin.payments.methods.crypto') }}"><span class="v"><bdi>{{ Money::usd($overview->refundsUsdCents) }}</bdi></span></td>
<td aria-hidden="true"></td>
<td class="num nowrap" data-label="{{ __('admin.payments.methods.stars') }}"><span class="v"><bdi>{{ Money::stars($overview->refundsStars) }}</bdi></span></td>
</tr>
</tbody>
</x-table>
<p class="hint">{{ __('admin.payments.revenue_hint') }}</p>
<h3>{{ __('admin.payments.queues') }}</h3>
<x-table :caption="__('admin.payments.queues')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.payments.counts.open') }}</th><td><a href="{{ url('/admin/payments/orders/status/open') }}">{{ Format::number($overview->openOrders) }}</a></td></tr>
<tr><th scope="row">{{ __('admin.payments.counts.underpaid') }}</th><td><a href="{{ url('/admin/payments/orders/status/underpaid') }}">{{ Format::number($overview->underpaidOrders) }}</a></td></tr>
<tr><th scope="row">{{ __('admin.payments.counts.fulfilled') }}</th><td>{{ Format::number($overview->fulfilledOrders) }}</td></tr>
<tr><th scope="row">{{ __('admin.payments.counts.review_orders') }}</th><td><a href="{{ url('/admin/payments/orders/status/review') }}">{{ Format::number($overview->reviewOrders) }}</a></td></tr>
<tr><th scope="row">{{ __('admin.payments.counts.review_open') }}</th><td><a href="{{ url('/admin/payments/review') }}" @class(['tag-danger' => $overview->reviewOpen > 0])>{{ Format::number($overview->reviewOpen) }}</a>@if ($reviewAge !== null) <span class="meta">{{ __('admin.payments.oldest', ['age' => trans_choice('admin.payments.minutes', $reviewAge, ['count' => Format::number($reviewAge)])]) }}</span>@endif</td></tr>
@if ($overview->reviewByKind !== [])
<tr><th scope="row">{{ __('admin.payments.counts.by_kind') }}</th><td>@foreach ($overview->reviewByKind as $kind => $count)<span>{{ __('admin.payments.review_kinds.'.$kind) }}&nbsp;{{ Format::number($count) }}</span>{{ $loop->last ? '' : ' · ' }}@endforeach</td></tr>
@endif
<tr><th scope="row">{{ __('admin.payments.counts.credit_outstanding') }}</th><td><bdi>{{ Money::usd($overview->creditOutstandingCents) }}</bdi> <span class="meta">{{ __('admin.payments.counts.credit_hint') }}</span></td></tr>
<tr><th scope="row">{{ __('admin.payments.counts.prices') }}</th><td><a href="{{ url('/admin/payments/prices') }}">{{ __('admin.payments.prices.version', ['version' => Format::number($overview->priceVersion)]) }}</a></td></tr>
<tr><th scope="row">{{ __('admin.payments.counts.outbox') }}</th><td>{{ Format::number($overview->outboxQueued) }}@if ($overview->outboxDead > 0) <span class="tag-danger">[&nbsp;{{ trans_choice('admin.payments.dead', $overview->outboxDead, ['count' => Format::number($overview->outboxDead)]) }}&nbsp;]</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.payments.counts.invariants') }}</th><td>@include('admin.payments.partials.invariants', ['invariants' => $invariants])</td></tr>
</tbody>
</x-table>
</div>
@endsection
