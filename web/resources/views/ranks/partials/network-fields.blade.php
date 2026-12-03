@use('App\View\Networks')
@php
    $assetOrder = ['USDT', 'USDC', 'BTC', 'ETH', 'LTC', 'BNB', 'POL', 'TRX', 'SOL', 'TON'];
    $assetCodes = [];
    foreach ($networkList as $network) {
        foreach ($network['assets'] as $asset) {
            $assetCodes[$asset] = true;
        }
    }
    $assetCodes = array_values(array_filter($assetOrder, static fn (string $asset): bool => isset($assetCodes[$asset])));
    $defaultNetwork = null;
    foreach ($networkList as $network) {
        if ($network['code'] === $chosenNetwork || $defaultNetwork === null) {
            $defaultNetwork = $network;
        }
    }
    if (! is_string($chosenAsset) && $defaultNetwork !== null) {
        $chosenAsset = array_values(array_filter($assetOrder, static fn (string $asset): bool => in_array($asset, $defaultNetwork['assets'], true)))[0] ?? null;
    }
    $networkErrors = $errors->get('network');
    $assetErrors = $errors->get('asset');
@endphp
<div class="field">
<label for="{{ $prefix }}-network">{{ __('public.checkout.network') }}</label>
<span class="select"><select id="{{ $prefix }}-network" name="network" required @if ($networkErrors !== []) aria-invalid="true" aria-describedby="{{ $prefix }}-network-error" @endif>
@foreach ($networkList as $network)
<option value="{{ $network['code'] }}" @selected($chosenNetwork === $network['code'])>{{ __('public.checkout.network_option', ['network' => Networks::name($network['code']), 'assets' => implode(', ', $network['assets'])]) }}</option>
@endforeach
</select></span>
<x-field-error id="{{ $prefix }}-network-error" :messages="$networkErrors" />
</div>
<div class="field">
<label for="{{ $prefix }}-asset">{{ __('public.checkout.asset') }}</label>
<span class="select"><select id="{{ $prefix }}-asset" name="asset" required aria-describedby="{{ $prefix }}-asset-hint @if ($assetErrors !== []) {{ $prefix }}-asset-error @endif" @if ($assetErrors !== []) aria-invalid="true" @endif>
@foreach ($assetCodes as $asset)
<option value="{{ $asset }}" @selected($chosenAsset === $asset)>{{ $asset }}</option>
@endforeach
</select></span>
<x-field-error id="{{ $prefix }}-asset-error" :messages="$assetErrors" />
<span class="hint" id="{{ $prefix }}-asset-hint">{{ __('public.checkout.asset_hint') }}</span>
</div>
