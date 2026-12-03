@php
    $admin = ($isAdmin ?? false) === true;
    $username = $subject->username;
@endphp
@unless ($self)
@if ($channelRestriction === null)
<fieldset class="zone">
<legend><h3>{{ __('admin.users.channel.restrict') }}</h3></legend>
<p class="hint">{{ __('admin.users.channel.restrict_hint') }}</p>
<form method="post" action="{{ url('/admin/users/'.rawurlencode($username).'/channel/restrict') }}" class="pform">
@csrf
<div class="fields">
<label for="restrict-expires">{{ __('admin.users.channel.expires') }}</label>
<div class="ctl">
<span class="select"><select id="restrict-expires" name="expires" required>
@foreach (['1d', '1w', '1M', 'never'] as $expiry)
<option value="{{ $expiry }}" @selected(old('expires', '1w') === $expiry)>{{ __('public.expiry.'.$expiry) }}</option>
@endforeach
</select></span>
<x-field-error :messages="$errors->get('expires')" />
</div>
@include('admin.partials.reason', ['prefix' => 'restrict'])
<div class="after acts"><x-button data-confirm="{{ __('admin.users.channel.restrict_confirm', ['username' => $username]) }}">{{ __('admin.users.channel.restrict') }}</x-button></div>
</div>
</form>
</fieldset>
@else
<fieldset class="zone">
<legend><h3>{{ __('admin.users.channel.unrestrict') }}</h3></legend>
<form method="post" action="{{ url('/admin/users/'.rawurlencode($username).'/channel/unrestrict') }}" class="pform">
@csrf
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'unrestrict'])
<div class="after acts"><x-button data-confirm="{{ __('admin.users.channel.unrestrict_confirm', ['username' => $username]) }}">{{ __('admin.users.channel.unrestrict') }}</x-button></div>
</div>
</form>
</fieldset>
@endif
@if ($admin && is_bool($groupsSuspended ?? null))
<fieldset class="zone">
<legend><h3>{{ $groupsSuspended ? __('admin.groups.unsuspend') : __('admin.groups.suspend') }}</h3></legend>
<form method="post" action="{{ url('/admin/users/'.rawurlencode($username).'/groups/'.($groupsSuspended ? 'lift' : 'suspend')) }}" class="pform">
@csrf
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'groups'])
<div class="after acts"><x-button :danger="! $groupsSuspended">{{ $groupsSuspended ? __('admin.groups.unsuspend') : __('admin.groups.suspend') }}</x-button></div>
</div>
</form>
</fieldset>
@endif
@if ($admin && $payAccount !== null)
<fieldset class="zone zone-danger">
<legend><h3>{{ __('admin.users.rank.set') }}</h3></legend>
<p class="hint">{{ __('admin.users.rank.set_hint') }}</p>
<form method="post" action="{{ url('/admin/users/'.rawurlencode($username).'/rank') }}" class="pform">
@csrf
<div class="fields">
<label for="rank-set">{{ __('admin.users.rank.rank') }}</label>
<div class="ctl">
<span class="select"><select id="rank-set" name="rank" required>
@foreach (['none', 'rich', 'elite'] as $choice)
<option value="{{ $choice }}" @selected(old('rank', $payAccount->rank) === $choice)>{{ $choice === 'none' ? __('account.rank.none') : __('public.ranks.tiers.'.$choice) }}</option>
@endforeach
</select></span>
<x-field-error :messages="$errors->get('rank')" />
</div>
@include('admin.partials.reason', ['prefix' => 'rank'])
@include('admin.partials.stepup-code', ['prefix' => 'rank'])
<div class="after acts"><x-button danger data-confirm="{{ __('admin.users.rank.set_confirm', ['username' => $username]) }}">{{ __('admin.users.rank.set') }}</x-button></div>
</div>
</form>
</fieldset>
@endif
@if ($admin && $telegramLink !== null && $telegramLink->linked)
<fieldset class="zone zone-danger">
<legend><h3>{{ __('admin.users.telegram.unlink') }}</h3></legend>
<p class="hint">{{ __('admin.users.telegram.unlink_hint') }}</p>
<form method="post" action="{{ url('/admin/users/'.rawurlencode($username).'/telegram/unlink') }}" class="pform">
@csrf
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'tg-unlink'])
@include('admin.partials.stepup-code', ['prefix' => 'tg-unlink'])
<div class="after acts"><x-button danger data-confirm="{{ __('admin.users.telegram.unlink_confirm', ['username' => $username]) }}">{{ __('admin.users.telegram.unlink') }}</x-button></div>
</div>
</form>
</fieldset>
@endif
@endunless
