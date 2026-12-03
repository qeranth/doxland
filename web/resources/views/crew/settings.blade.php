@use('App\View\Crews')
@extends('layouts.site')
@php
    $crewView = Crews::from($crew ?? null);
    $crewRole = Crews::role($viewer ?? null);
@endphp

@section('title', __('community.crews.settings'))
@section('robots', 'noindex, nofollow')

@section('content')
@if ($crewView === null || ! in_array($crewRole, ['owner', 'admin'], true))
<x-empty :text="__('public.crew.gone')" />
@else
<div class="panel cm-page">
<p class="dm-back"><a href="{{ $crewView->url() }}">&lt;- <span dir="ltr">{{ $crewView->label() }}</span></a></p>
<h2>{{ __('community.crews.settings') }}</h2>
<form method="post" action="{{ $crewView->url('/settings') }}" class="form narrow">
@csrf
@include('crew.partials.form', ['crewOwner' => $crewRole === 'owner'])
<div class="submit"><x-button :primary="true">{{ __('account.profile.save') }}</x-button></div>
</form>
@if ($crewRole === 'owner')
<h3 id="ownership">{{ __('community.crews.ownership') }}</h3>
<form method="post" action="{{ $crewView->url('/transfer') }}" class="form narrow">
@csrf
<input type="hidden" name="confirm" value="1">
<div class="field">
<label for="crew-transfer">{{ __('community.messages.username') }}</label>
<span class="inline-ctl"><input type="text" id="crew-transfer" name="username" required minlength="3" maxlength="24" pattern="[a-z0-9_]{3,24}" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr"><x-button>{{ __('community.crews.transfer') }}</x-button></span>
</div>
</form>
<form method="post" action="{{ $crewView->url('/delete') }}" class="zone">
@csrf
<input type="hidden" name="confirm" value="1">
<p class="hint">{{ __('community.crews.delete_confirm', ['tag' => $crewView->label()]) }}</p>
<x-button :danger="true" data-confirm="{{ __('community.crews.delete_confirm', ['tag' => $crewView->label()]) }}">{{ __('community.crews.delete') }}</x-button>
</form>
@endif
</div>
@endif
@endsection
