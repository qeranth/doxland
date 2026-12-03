@use('App\View\Networks')
@extends('layouts.site')

@section('title', __('admin.payments.networks.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'payments'])
@include('admin.payments.partials.nav', ['paymentSection' => 'networks'])
<h3>{{ __('admin.payments.networks.title') }}</h3>
<p>{{ __('admin.payments.networks.intro') }}</p>
@include('admin.payments.partials.networks', ['networks' => $networks, 'compact' => false])
@if ($networks !== [])
<fieldset class="zone zone-danger">
<legend><h3>{{ __('admin.payments.rescan.title') }}</h3></legend>
<p class="hint">{{ __('admin.payments.rescan.hint') }}</p>
@foreach ($networks as $network)
@if ($network->enabled)
<details class="disclose" @if (old('network') === $network->code) open @endif>
<summary>[&nbsp;{{ __('admin.payments.rescan.open', ['network' => Networks::name($network->code)]) }}&nbsp;]</summary>
<form method="post" action="{{ url('/admin/payments/watchers/'.rawurlencode($network->code).'/rescan') }}" class="pform">
@csrf
<input type="hidden" name="network" value="{{ $network->code }}">
<div class="fields">
<label for="rescan-{{ $network->code }}-from">{{ __('admin.payments.rescan.from') }}</label>
<div class="ctl">
<input type="text" id="rescan-{{ $network->code }}-from" name="from" required maxlength="18" pattern="[0-9]{1,18}" inputmode="numeric" autocomplete="off" dir="ltr" class="code-input" aria-describedby="rescan-{{ $network->code }}-from-hint">
<span class="hint" id="rescan-{{ $network->code }}-from-hint">{{ __('admin.payments.rescan.from_hints.'.$network->code) }}</span>
@if (old('network') === $network->code)
<x-field-error :messages="$errors->get('from')" />
@endif
</div>
@include('admin.partials.reason', ['prefix' => 'rescan-'.$network->code])
@include('admin.partials.stepup-code', ['prefix' => 'rescan-'.$network->code, 'codeErrorsHere' => old('network') === $network->code])
<div class="after acts"><x-button danger data-confirm="{{ __('admin.payments.rescan.confirm', ['network' => Networks::name($network->code)]) }}">{{ __('admin.payments.rescan.submit') }}</x-button></div>
</div>
</form>
</details>
@endif
@endforeach
</fieldset>
<p class="hint">{{ __('admin.common.reauth_hint') }}</p>
@endif
</div>
@endsection
