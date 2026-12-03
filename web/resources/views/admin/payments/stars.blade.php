@use('App\View\Format')
@use('App\View\Money')
@extends('layouts.site')

@section('title', __('admin.payments.stars.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php($names = $usernames ?? [])

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'stars'])
<h3>{{ __('admin.payments.stars.title') }}</h3>
@if ($items !== [])
<x-table :rows="count($items)" :caption="__('admin.payments.stars.title')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.payments.columns.received') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.ref') }}</th>
<th scope="col">{{ __('admin.payments.columns.user') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.columns.stars') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.state') }}</th>
</tr>
</thead>
<tbody>
@foreach ($items as $payment)
<tr>
<td class="nowrap" data-label="{{ __('admin.payments.columns.received') }}"><span class="v"><a href="{{ url('/admin/payments/stars/'.rawurlencode($payment->id)) }}"><time datetime="{{ Format::iso($payment->receivedAt) }}" title="{{ Format::timeUtc($payment->receivedAt) }}">{{ Format::time($payment->receivedAt) }}</time></a></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.ref') }}"><span class="v">@if ($payment->orderRef !== null)<a href="{{ url('/admin/payments/orders/'.rawurlencode($payment->orderRef)) }}"><code>{{ Money::ref($payment->orderRef) }}</code></a>@else<span class="meta">-</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.user') }}"><span class="v">@include('admin.payments.partials.user', ['userId' => $payment->userId, 'names' => $names])</span></td>
<td class="num nowrap" data-label="{{ __('admin.payments.columns.stars') }}"><span class="v"><bdi>{{ Money::stars($payment->stars) }}</bdi></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.state') }}"><span class="v"><span @class(['tag-danger' => in_array($payment->state, ['refund_requested', 'auto_refund'], true)])>{{ __('admin.payments.stars_states.'.$payment->state) }}</span>@if ($payment->refund !== null && $payment->refund->state === 'failed') <span class="tag-danger">[&nbsp;{{ __('admin.payments.stars.refund_failed') }}&nbsp;]</span>@endif</span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.payments.stars.none') }}</p>
@endif
<x-pager :next="$next" :first="request()->routeIs('admin.payments.stars.after') ? url('/admin/payments/stars') : null" />
</div>
@endsection
