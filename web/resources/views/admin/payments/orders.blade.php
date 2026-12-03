@use('App\View\Format')
@use('App\View\Money')
@extends('layouts.site')

@section('title', __('admin.payments.orders.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $names = $usernames ?? [];
    $states = ['open', 'underpaid', 'review', 'fulfilled', 'expired', 'cancelled', 'credited', 'refunded', 'reversed'];
    $filters = ['all' => url('/admin/payments/orders')];
    $labels = ['all' => __('admin.payments.all')];
    foreach ($states as $value) {
        $filters[$value] = url('/admin/payments/orders/status/'.$value);
        $labels[$value] = __('admin.payments.order_states.'.$value);
    }
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'orders'])
<h3>{{ __('admin.payments.orders.title') }}@if ($state !== null) / {{ __('admin.payments.order_states.'.$state) }}@endif</h3>
@include('admin.partials.status-filter', ['current' => $state ?? 'all', 'statuses' => $filters, 'labels' => $labels])
@if ($items !== [])
<x-table :rows="count($items)" :caption="__('admin.payments.orders.title')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.payments.columns.ref') }}</th>
<th scope="col">{{ __('admin.payments.columns.user') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.product') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.method') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.columns.price') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.state') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.created') }}</th>
</tr>
</thead>
<tbody>
@foreach ($items as $order)
<tr>
<td class="nowrap" data-label="{{ __('admin.payments.columns.ref') }}"><span class="v"><a href="{{ url('/admin/payments/orders/'.rawurlencode($order->ref)) }}"><code>{{ Money::ref($order->ref) }}</code></a></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.user') }}"><span class="v">@include('admin.payments.partials.user', ['userId' => $order->userId, 'names' => $names])</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.product') }}"><span class="v">{{ __('public.order.products.'.$order->product) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.method') }}"><span class="v">{{ __('admin.payments.methods.'.$order->method) }}</span></td>
<td class="num nowrap" data-label="{{ __('admin.payments.columns.price') }}"><span class="v"><bdi>{{ $order->currency === 'XTR' ? Money::stars($order->price) : Money::usd($order->price) }}</bdi></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.state') }}"><span class="v">@include('admin.payments.partials.order-state', ['state' => $order->state])</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.created') }}"><span class="v"><time datetime="{{ Format::iso($order->createdAt) }}" title="{{ Format::timeUtc($order->createdAt) }}">{{ Format::time($order->createdAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.payments.orders.none') }}</p>
@endif
<x-pager :next="$next" />
</div>
@endsection
