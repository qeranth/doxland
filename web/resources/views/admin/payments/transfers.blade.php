@use('App\View\Format')
@use('App\View\Money')
@use('App\View\Networks')
@extends('layouts.site')

@section('title', __('admin.payments.transfers.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $states = ['seen', 'final', 'orphaned', 'reversed', 'dust'];
    $filters = ['all' => url('/admin/payments/transfers')];
    $labels = ['all' => __('admin.payments.all')];
    foreach ($states as $value) {
        $filters[$value] = url('/admin/payments/transfers/status/'.$value);
        $labels[$value] = __('public.order.transfer_states.'.$value);
    }
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'transfers'])
<h3>{{ __('admin.payments.transfers.title') }}@if ($state !== null) / {{ __('public.order.transfer_states.'.$state) }}@endif</h3>
@include('admin.partials.status-filter', ['current' => $state ?? 'all', 'statuses' => $filters, 'labels' => $labels])
@if ($items !== [])
<x-table :rows="count($items)" :caption="__('admin.payments.transfers.title')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.payments.columns.network') }}</th>
<th scope="col">{{ __('admin.payments.columns.tx') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.amount') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.columns.value') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.state') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.match') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.seen') }}</th>
</tr>
</thead>
<tbody>
@foreach ($items as $transfer)
<tr>
<td class="nowrap" data-label="{{ __('admin.payments.columns.network') }}"><span class="v">{{ Networks::name($transfer->network) }}</span></td>
<td data-label="{{ __('admin.payments.columns.tx') }}"><span class="v"><a href="{{ url('/admin/payments/transfers/'.rawurlencode($transfer->id)) }}"><code class="wrap-any">{{ $transfer->txid }}</code></a></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.amount') }}"><span class="v" dir="ltr"><code>{{ Money::amountText($transfer->amountText) }}</code> {{ Networks::asset($transfer->asset) }}</span></td>
<td class="num nowrap" data-label="{{ __('admin.payments.columns.value') }}"><span class="v">@if ($transfer->valueCents !== null)<bdi>{{ Money::usd($transfer->valueCents) }}</bdi>@else<span class="meta">-</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.state') }}"><span class="v"><span @class(['tag-danger' => in_array($transfer->state, ['orphaned', 'reversed'], true)])>{{ __('public.order.transfer_states.'.$transfer->state) }}</span></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.match') }}"><span class="v"><span @class(['tag-danger' => $transfer->match === 'review'])>{{ __('admin.payments.matches.'.$transfer->match) }}</span>@if ($transfer->orderRef !== null) <a href="{{ url('/admin/payments/orders/'.rawurlencode($transfer->orderRef)) }}"><code>{{ Money::ref($transfer->orderRef) }}</code></a>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.seen') }}"><span class="v"><time datetime="{{ Format::iso($transfer->firstSeenAt) }}" title="{{ Format::timeUtc($transfer->firstSeenAt) }}">{{ Format::time($transfer->firstSeenAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.payments.transfers.none') }}</p>
@endif
<x-pager :next="$next" />
</div>
@endsection
