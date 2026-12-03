@use('App\View\Format')
@use('App\View\Money')
@extends('layouts.site')

@section('title', __('admin.payments.prices.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $names = $usernames ?? [];
    $decimal = static fn (int $cents): string => intdiv($cents, 100).'.'.sprintf('%02d', $cents % 100);
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'prices'])
<h3>{{ __('admin.payments.prices.title') }}</h3>
<p class="status-line">{{ __('admin.payments.prices.version', ['version' => Format::number($current->version)]) }} · {{ Format::timeTag($current->createdAt) }}</p>
@include('admin.payments.partials.price-set', ['set' => $current])
<p class="hint">{{ __('admin.payments.prices.open_orders_hint') }}</p>

<fieldset class="zone">
<legend><h3>{{ __('admin.payments.prices.change') }}</h3></legend>
<p class="hint">{{ __('admin.payments.prices.change_hint') }}</p>
<form method="post" action="{{ url('/admin/payments/prices/preview') }}" class="pform">
@csrf
<div class="fields">
<label for="price-rich">{{ __('admin.payments.prices.rich_usd') }}</label>
<div class="ctl">
<input type="text" id="price-rich" name="rich_usd" required maxlength="7" pattern="[0-9]{1,4}\.[0-9]{2}" inputmode="decimal" autocomplete="off" dir="ltr" class="code-input" value="{{ old('rich_usd', $decimal($current->richUsdCents)) }}" @if ($errors->has('rich_usd')) aria-invalid="true" @endif>
<x-field-error :messages="$errors->get('rich_usd')" />
</div>
<label for="price-elite">{{ __('admin.payments.prices.elite_usd') }}</label>
<div class="ctl">
<input type="text" id="price-elite" name="elite_usd" required maxlength="7" pattern="[0-9]{1,4}\.[0-9]{2}" inputmode="decimal" autocomplete="off" dir="ltr" class="code-input" value="{{ old('elite_usd', $decimal($current->eliteUsdCents)) }}" @if ($errors->has('elite_usd')) aria-invalid="true" @endif>
<x-field-error :messages="$errors->get('elite_usd')" />
</div>
<label for="price-stars">{{ __('admin.payments.prices.stars_per_usd') }}</label>
<div class="ctl">
<input type="text" id="price-stars" name="stars_per_usd" required maxlength="3" pattern="[0-9]{2,3}" inputmode="numeric" autocomplete="off" dir="ltr" class="code-input" value="{{ old('stars_per_usd', (string) $current->starsPerUsd) }}" aria-describedby="price-stars-hint" @if ($errors->has('stars_per_usd')) aria-invalid="true" @endif>
<x-field-error :messages="$errors->get('stars_per_usd')" />
<span class="hint" id="price-stars-hint">{{ __('admin.payments.prices.stars_hint') }}</span>
</div>
<label for="price-reason">{{ __('admin.common.reason') }}</label>
<div class="ctl">
<input type="text" id="price-reason" name="reason" required maxlength="500" autocomplete="off" value="{{ old('reason') }}" aria-describedby="price-reason-hint">
<x-field-error :messages="$errors->get('reason')" />
<span class="hint" id="price-reason-hint">{{ __('admin.common.reason_hint') }}</span>
</div>
<div class="after acts"><x-button>{{ __('admin.payments.prices.preview') }}</x-button></div>
</div>
</form>
</fieldset>

<h3>{{ __('admin.payments.prices.history') }}</h3>
@if ($history !== [])
<x-table :rows="count($history)" :caption="__('admin.payments.prices.history')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink num">{{ __('admin.payments.columns.version') }}</th>
<th scope="col" class="shrink num">{{ __('public.ranks.tiers.rich') }}</th>
<th scope="col" class="shrink num">{{ __('public.ranks.tiers.elite') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.prices.stars_per_usd') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.created') }}</th>
<th scope="col">{{ __('admin.common.reason') }}</th>
</tr>
</thead>
<tbody>
@foreach ($history as $set)
<tr>
<td class="num" data-label="{{ __('admin.payments.columns.version') }}"><span class="v">{{ Format::number($set->version) }}</span></td>
<td class="num nowrap" data-label="{{ __('public.ranks.tiers.rich') }}"><span class="v"><bdi>{{ Money::usd($set->richUsdCents) }}</bdi></span></td>
<td class="num nowrap" data-label="{{ __('public.ranks.tiers.elite') }}"><span class="v"><bdi>{{ Money::usd($set->eliteUsdCents) }}</bdi></span></td>
<td class="num" data-label="{{ __('admin.payments.prices.stars_per_usd') }}"><span class="v">{{ Format::number($set->starsPerUsd) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.created') }}"><span class="v"><time datetime="{{ Format::iso($set->createdAt) }}" title="{{ Format::timeUtc($set->createdAt) }}">{{ Format::time($set->createdAt) }}</time>@if ($set->createdBy !== null) · @include('admin.payments.partials.user', ['userId' => $set->createdBy, 'names' => $names])@endif</span></td>
<td data-label="{{ __('admin.common.reason') }}"><span class="v">@if (($set->reason ?? '') !== '')<bdi class="pre-wrap">{{ $set->reason }}</bdi>@else<span class="meta">-</span>@endif</span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.payments.prices.no_history') }}</p>
@endif
</div>
@endsection
