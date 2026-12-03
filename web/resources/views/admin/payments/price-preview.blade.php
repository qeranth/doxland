@use('App\View\Format')
@use('App\View\Money')
@extends('layouts.site')

@section('title', __('admin.payments.prices.preview_title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'prices'])
<h3>{{ __('admin.payments.prices.preview_title') }}</h3>
<p class="actions"><a href="{{ url('/admin/payments/prices') }}">[&nbsp;{{ __('admin.payments.prices.back') }}&nbsp;]</a></p>
@foreach ($preview->warnings as $warning)
<x-notice type="info">{{ __('admin.payments.prices.warnings.'.$warning) }}</x-notice>
@endforeach
<x-table :rows="count($preview->products)" :caption="__('admin.payments.prices.preview_title')" class="stack">
<thead>
<tr>
<th scope="col">{{ __('admin.payments.columns.product') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.prices.old') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.prices.new') }}</th>
</tr>
</thead>
<tbody>
@foreach ($preview->products as $product)
<tr>
<td data-label="{{ __('admin.payments.columns.product') }}"><span class="v">{{ __('public.order.products.'.$product->code) }}</span></td>
<td class="num nowrap" data-label="{{ __('admin.payments.prices.old') }}"><span class="v"><bdi>{{ Money::usd($product->oldCents) }}</bdi> · <bdi class="meta">{{ Money::stars($product->oldStars) }}</bdi></span></td>
<td class="num nowrap" data-label="{{ __('admin.payments.prices.new') }}"><span class="v"><bdi>{{ Money::usd($product->newCents) }}</bdi> · <bdi class="meta">{{ Money::stars($product->newStars) }}</bdi></span></td>
</tr>
@endforeach
</tbody>
</x-table>
<x-table :caption="__('admin.payments.prices.preview_title')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.payments.prices.stars_per_usd') }}</th><td>{{ Format::number($preview->oldStarsPerUsd) }} → <strong>{{ Format::number($preview->newStarsPerUsd) }}</strong></td></tr>
<tr><th scope="row">{{ __('admin.payments.prices.margin') }}</th><td><bdi dir="ltr">{{ Money::bps($preview->marginBps) }}</bdi></td></tr>
<tr><th scope="row">{{ __('admin.payments.prices.open_orders') }}</th><td>{{ trans_choice('admin.payments.prices.unaffected', $preview->openOrders, ['count' => Format::number($preview->openOrders)]) }}</td></tr>
<tr><th scope="row">{{ __('admin.common.reason') }}</th><td><bdi class="pre-wrap">{{ $preview->reason }}</bdi></td></tr>
</tbody>
</x-table>
<fieldset class="zone zone-danger">
<legend><h3>{{ __('admin.payments.prices.apply') }}</h3></legend>
<p class="hint">{{ __('admin.payments.prices.apply_hint') }}</p>
<form method="post" action="{{ url('/admin/payments/prices/preview/'.rawurlencode($token).'/apply') }}" class="pform">
@csrf
<div class="fields">
<div class="after"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.common.confirm') }}</label></div>
@include('admin.partials.stepup-code', ['prefix' => 'price'])
<div class="after acts"><x-button danger data-confirm="{{ __('admin.payments.prices.apply_confirm') }}">{{ __('admin.payments.prices.apply') }}</x-button></div>
</div>
</form>
</fieldset>
<p class="hint">{{ __('admin.common.reauth_hint') }}</p>
</div>
@endsection
