@use('App\View\Format')
@use('App\View\Money')
@extends('layouts.site')

@section('title', __('account.delete.title'))

@section('modules', 'account')

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'delete'])
<h3>{{ __('account.delete.title') }}</h3>
<p>{{ __('account.delete.text') }}</p>
<ul class="list">
<li>{{ __('account.delete.erase.comments') }}</li>
<li>{{ __('account.delete.erase.collections') }}</li>
<li>{{ __('account.delete.erase.social') }}</li>
<li>{{ __('account.delete.erase.removed') }}</li>
<li>{{ __('account.delete.erase.batches') }}</li>
<li>{{ __('account.delete.erase.payments') }}</li>
</ul>
@if (($eraseCheck ?? null) !== null && ($eraseCheck->creditCents > 0 || $eraseCheck->openOrders > 0))
<x-notice type="error">@if ($eraseCheck->creditCents > 0){{ __('account.delete.payments.credit', ['amount' => Money::usd($eraseCheck->creditCents)]) }}@endif @if ($eraseCheck->openOrders > 0){{ trans_choice('account.delete.payments.open_orders', $eraseCheck->openOrders, ['count' => Format::number($eraseCheck->openOrders)]) }}@endif</x-notice>
@endif
@if ($errors->has('delete'))
<x-notice type="error" id="delete-error">{{ $errors->first('delete') }}</x-notice>
@endif
@if ($blocked !== null)
<x-notice type="info">{{ __('account.delete.'.$blocked) }}</x-notice>
@else
<fieldset class="zone zone-danger">
<legend><h3>{{ __('account.delete.zone') }}</h3></legend>
<form method="post" action="{{ route('account.destroy') }}" class="pform" data-clear-drafts data-nav="reload">
@csrf
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<div class="fields">
<label for="confirm-username">{{ __('account.delete.username') }}</label>
<div class="ctl">
<input type="text" id="confirm-username" name="username" required maxlength="24" pattern="{{ preg_quote($user->username, '/') }}" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr" aria-describedby="confirm-username-hint @if ($errors->has('delete')) delete-error @endif">
<span class="hint" id="confirm-username-hint">{{ __('account.delete.username_hint', ['username' => $user->username]) }}</span>
</div>
<div class="after"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('account.delete.confirm') }}</label></div>
<div class="after acts"><x-button danger data-confirm="{{ __('account.delete.submit_confirm') }}">{{ __('account.delete.submit') }}</x-button></div>
</div>
</form>
</fieldset>
@endif
</div>
@endsection
