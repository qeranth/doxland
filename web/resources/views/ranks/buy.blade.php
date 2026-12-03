@use('App\View\Format')
@use('App\View\Money')
@use('App\View\Networks')
@extends('layouts.site')

@php
    $item = $catalog->product($product);
    $heading = $product === 'upgrade' ? __('public.checkout.title_upgrade') : __('public.checkout.title', ['rank' => __('public.ranks.tiers.'.$product)]);
    $frozen = $catalog->account !== null && $catalog->account->frozen;
    $cryptoNetworks = $catalog->offeredNetworks();
    $price = $item !== null ? $item->usdCents : 0;
    $networkMinimum = $cryptoNetworks === [] ? $price : min(array_map(static fn (object $network): int => min(array_map(static fn (object $asset): int => $asset->minCents, $network->enabledAssets())), $cryptoNetworks));
    $applied = min(max(0, $creditCents), max(0, $price - $networkMinimum));
    $methods = [
        'crypto' => $networks !== [] && $cryptoNetworks !== [],
        'stars' => $catalog->methods->stars->enabled && $item !== null && $item->stars > 0,
        'credit' => $catalog->methods->credit->enabled && $item !== null && $creditCents >= $price,
    ];
    $chosen = old('method');
    if (! is_string($chosen) || ($methods[$chosen] ?? false) !== true) {
        $chosen = $methods['credit'] ? 'credit' : array_key_first(array_filter($methods));
    }
    $useCredit = old('use_credit') === '1' || (old('method') === null && $applied > 0);
    $orderable = $item !== null && $item->offered && ! $frozen && $chosen !== null;
@endphp

@section('title', $heading)
@section('robots', 'noindex, nofollow')

@section('content')
<h2>{{ $heading }}@if ($item !== null) · <bdi>{{ Money::usd($item->usdCents) }}</bdi>@endif</h2>
@if ($item === null)
<x-notice type="error">{{ __('public.checkout.unknown') }} <a href="{{ route('ranks') }}">[&nbsp;{{ __('public.checkout.back') }}&nbsp;]</a></x-notice>
@else
<p class="meta"><x-rank-badge :rank="$item->rankTo" /> {{ __('public.checkout.lifetime') }}@if ($creditCents > 0) · <bdi>{{ __('public.checkout.your_credit', ['amount' => Money::usd($creditCents)]) }}</bdi>@endif</p>
@if ($frozen)
<x-notice type="error">{{ __('public.ranks.frozen') }}</x-notice>
@elseif (! $item->offered)
<x-notice type="error">{{ __('public.checkout.reasons.'.($item->reason ?? 'rank_not_eligible')) }} <a href="{{ route('ranks') }}">[&nbsp;{{ __('public.checkout.back') }}&nbsp;]</a></x-notice>
@elseif ($chosen === null)
<x-notice type="info">{{ __('public.ranks.closed') }}</x-notice>
@endif
@foreach (['form', 'form_token', 'product'] as $field)
@foreach ($errors->get($field) as $message)
<x-notice type="error">{{ $message }}</x-notice>
@endforeach
@endforeach
@if ($orderable)
<form method="post" action="{{ route('ranks.buy.store', ['product' => $product]) }}" class="form narrow" data-nav="reload">
@csrf
<x-form-token :token="$formToken" />
<fieldset class="methods" @if ($errors->get('method') !== []) aria-describedby="method-error" @endif>
<legend>{{ __('public.checkout.method') }}</legend>
<x-field-error id="method-error" :messages="$errors->get('method')" />
<div class="method">
<label><input type="radio" name="method" value="crypto" @checked($chosen === 'crypto') @disabled(! $methods['crypto'])><span class="m-name">{{ __('public.checkout.methods.crypto') }}</span></label>
@if ($methods['crypto'])
<div class="fields">
@include('ranks.partials.network-fields', ['networkList' => $networks, 'prefix' => 'checkout', 'chosenNetwork' => old('network'), 'chosenAsset' => old('asset')])
@if ($applied > 0)
<label class="check"><input type="checkbox" name="use_credit" value="1" @checked($useCredit)>{{ __('public.checkout.use_credit', ['credit' => Money::usd($applied), 'due' => Money::usd($price - $applied)]) }}</label>
<p class="hint">{{ __('public.checkout.use_credit_hint') }}</p>
@endif
</div>
@else
<p class="hint">{{ __('public.checkout.unavailable') }}</p>
@endif
</div>
<div class="method">
<label><input type="radio" name="method" value="stars" @checked($chosen === 'stars') @disabled(! $methods['stars'])><span class="m-name">{{ __('public.checkout.methods.stars') }}</span></label>
<p class="hint">@if ($methods['stars']){{ __('public.checkout.stars_hint', ['stars' => Money::stars($item->stars)]) }}@else{{ __('public.checkout.unavailable') }}@endif</p>
</div>
<div class="method">
<label><input type="radio" name="method" value="credit" @checked($chosen === 'credit') @disabled(! $methods['credit'])><span class="m-name">{{ __('public.checkout.methods.credit') }}</span></label>
<p class="hint">@if ($methods['credit']){{ __('public.checkout.credit_hint', ['amount' => Money::usd($price)]) }}@elseif ($catalog->methods->credit->enabled){{ __('public.checkout.credit_short', ['amount' => Money::usd($price), 'credit' => Money::usd(max(0, $creditCents))]) }}@else{{ __('public.checkout.unavailable') }}@endif</p>
</div>
</fieldset>
<div class="submit"><x-button :primary="true">{{ __('public.checkout.continue') }}</x-button></div>
<p class="hint">{{ __('public.checkout.terms') }} <a href="{{ route('tos') }}">[&nbsp;{{ __('common.footer.terms') }}&nbsp;]</a></p>
</form>
@if ($methods['crypto'])
<details class="more disclose">
<summary>[&nbsp;{{ __('public.checkout.networks_title') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
<x-table :rows="count($cryptoNetworks)" :caption="__('public.checkout.networks_title')" class="cards">
<thead>
<tr>
<th scope="col">{{ __('public.checkout.columns.network') }}</th>
<th scope="col">{{ __('public.checkout.columns.assets') }}</th>
<th scope="col" class="shrink">{{ __('public.checkout.columns.minimum') }}</th>
<th scope="col" class="shrink">{{ __('public.checkout.columns.confirmation') }}</th>
</tr>
</thead>
<tbody>
@foreach ($cryptoNetworks as $network)
@php
    $networkAssets = $network->enabledAssets();
    $minimum = min(array_map(static fn (object $asset): int => $asset->minCents, $networkAssets));
    $minutes = max(array_map(static fn (object $asset): int => $asset->confirmMinutes, $networkAssets));
@endphp
<tr>
<td data-label="{{ __('public.checkout.columns.network') }}">{{ Networks::name($network->code) }}</td>
<td data-label="{{ __('public.checkout.columns.assets') }}"><bdi dir="ltr">{{ implode(', ', array_map(static fn (object $asset): string => $asset->code.(Networks::standard($network->code, $asset->code) !== null ? ' ('.Networks::standard($network->code, $asset->code).')' : ''), $networkAssets)) }}</bdi></td>
<td class="nowrap" data-label="{{ __('public.checkout.columns.minimum') }}"><bdi>{{ Money::usd($minimum) }}</bdi></td>
<td class="nowrap" data-label="{{ __('public.checkout.columns.confirmation') }}">{{ trans_choice('public.checkout.minutes', $minutes, ['count' => Format::number($minutes)]) }}</td>
</tr>
@endforeach
</tbody>
</x-table>
<p class="hint">{{ __('public.checkout.networks_hint') }}</p>
</div>
</details>
@endif
@endif
@endif
@endsection
