@use('App\View\Format')
@use('App\View\Money')
@extends('layouts.site')

@section('title', __('admin.payments.stars.detail').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $names = $usernames ?? [];
    $refundable = ($forms['refund'] ?? false) === true;
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'stars'])
<h3>{{ __('admin.payments.stars.detail') }}</h3>
<p class="actions"><a href="{{ url('/admin/payments/stars') }}">[&nbsp;{{ __('admin.payments.stars.back') }}&nbsp;]</a></p>
<x-table :caption="__('admin.payments.stars.detail')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.payments.columns.stars') }}</th><td><bdi>{{ Money::stars($payment->stars) }}</bdi></td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.state') }}</th><td>{{ __('admin.payments.stars_states.'.$payment->state) }}</td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.ref') }}</th><td>@if ($payment->orderRef !== null)<a href="{{ url('/admin/payments/orders/'.rawurlencode($payment->orderRef)) }}"><code>{{ Money::ref($payment->orderRef) }}</code></a>@else<span class="meta">-</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.user') }}</th><td>@include('admin.payments.partials.user', ['userId' => $payment->userId, 'names' => $names])</td></tr>
<tr><th scope="row">{{ __('admin.payments.stars.payer') }}</th><td><code>{{ $payment->payerTgId }}</code></td></tr>
<tr><th scope="row">{{ __('admin.payments.stars.charge') }}</th><td><code class="wrap-any">{{ $payment->chargeId }}</code></td></tr>
<tr><th scope="row">{{ __('admin.payments.columns.received') }}</th><td>{{ Format::timeTag($payment->receivedAt) }}</td></tr>
@if ($payment->refund !== null)
<tr><th scope="row">{{ __('admin.payments.stars.refund') }}</th><td>{{ __('admin.payments.stars.refund_kinds.'.$payment->refund->kind) }} · <span @class(['tag-danger' => $payment->refund->state === 'failed'])>{{ __('admin.payments.stars.refund_states.'.$payment->refund->state) }}</span>@if ($payment->refund->doneAt !== null) · {{ Format::timeTag($payment->refund->doneAt) }}@endif @if ($payment->refund->lastError !== null)<span class="meta">(<code>{{ $payment->refund->lastError }}</code>)</span>@endif @if (($payment->refund->reason ?? '') !== '')<br><bdi class="pre-wrap">{{ $payment->refund->reason }}</bdi>@endif</td></tr>
@endif
</tbody>
</x-table>
@if ($refundable)
<fieldset class="zone zone-danger">
<legend><h3>{{ __('admin.payments.stars.refund_title') }}</h3></legend>
<p class="hint">{{ __('admin.payments.stars.refund_hint', ['stars' => Money::stars($payment->stars)]) }}</p>
<form method="post" action="{{ url('/admin/payments/stars/'.rawurlencode($payment->id).'/refund') }}" class="pform">
@csrf
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'stars-refund'])
@include('admin.partials.stepup-code', ['prefix' => 'stars-refund'])
<div class="after acts"><x-button danger data-confirm="{{ __('admin.payments.stars.refund_confirm') }}">{{ $payment->refund !== null && $payment->refund->state === 'failed' ? __('admin.payments.stars.refund_retry') : __('admin.payments.stars.refund_submit') }}</x-button></div>
</div>
</form>
</fieldset>
<p class="hint">{{ __('admin.common.reauth_hint') }}</p>
@endif
</div>
@endsection
