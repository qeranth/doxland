@use('App\View\Format')
@use('App\View\Money')
@use('App\View\Networks')
@extends('layouts.site')

@section('title', __('admin.payments.review.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $current = $state ?? 'open';
    $filters = [];
    $labels = [];
    foreach (['open', 'waiting_customer', 'auto', 'resolved'] as $value) {
        $filters[$value] = $value === 'open' ? url('/admin/payments/review') : url('/admin/payments/review/status/'.$value);
        $labels[$value] = __('admin.payments.review_states.'.$value);
    }
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'review'])
<h3>{{ __('admin.payments.review.title') }} / {{ __('admin.payments.review_states.'.$current) }}</h3>
@include('admin.partials.status-filter', ['current' => $current, 'statuses' => $filters, 'labels' => $labels])
<p class="hint">{{ __('admin.payments.review.intro') }}</p>
@if ($items !== [])
<x-table :rows="count($items)" :caption="__('admin.payments.review.title')" class="stack">
<thead>
<tr>
<th scope="col">{{ __('admin.payments.columns.kind') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.ref') }}</th>
<th scope="col">{{ __('admin.payments.columns.transfer') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.state') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.created') }}</th>
</tr>
</thead>
<tbody>
@foreach ($items as $item)
<tr>
<td data-label="{{ __('admin.payments.columns.kind') }}"><span class="v"><a href="{{ url('/admin/payments/review/'.rawurlencode($item->id)) }}">{{ __('admin.payments.review_kinds.'.$item->kind) }}</a></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.ref') }}"><span class="v">@if ($item->order !== null)<a href="{{ url('/admin/payments/orders/'.rawurlencode($item->order->ref)) }}"><code>{{ Money::ref($item->order->ref) }}</code></a>@else<span class="meta">-</span>@endif</span></td>
<td data-label="{{ __('admin.payments.columns.transfer') }}"><span class="v">@if ($item->transfer !== null)<span class="nowrap">{{ Networks::name($item->transfer->network) }}</span> <span class="nowrap" dir="ltr"><code>{{ Money::amountText($item->transfer->amountText) }}</code> {{ Networks::asset($item->transfer->asset) }}</span>@if ($item->transfer->valueCents !== null) <span class="meta nowrap"><bdi>{{ Money::usd($item->transfer->valueCents) }}</bdi></span>@endif @elseif ($item->starsPayment !== null)<bdi>{{ Money::stars($item->starsPayment->stars) }}</bdi>@else<span class="meta">-</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.state') }}"><span class="v">{{ __('admin.payments.review_states.'.$item->state) }}@if ($item->resolution !== null) <span class="meta">· {{ __('admin.payments.resolutions.'.$item->resolution) }}</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.created') }}"><span class="v"><time datetime="{{ Format::iso($item->createdAt) }}" title="{{ Format::timeUtc($item->createdAt) }}">{{ Format::time($item->createdAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.payments.review.none') }}</p>
@endif
<x-pager :next="$next" />
</div>
@endsection
