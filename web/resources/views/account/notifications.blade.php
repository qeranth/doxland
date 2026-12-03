@use('App\View\Panel\NotificationTypes')
@extends('layouts.site')

@section('title', __('community.settings.title'))

@php
    $site = old('site', $prefs->site);
    $telegram = old('telegram', $prefs->telegram);
    $site = is_array($site) ? $site : [];
    $telegram = is_array($telegram) ? $telegram : [];
    $linked = $prefs->telegramLinked;
@endphp

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'notifications'])
<h3>{{ __('community.settings.title') }}</h3>
<p class="hint">{{ __('community.settings.intro') }}</p>
<form method="post" action="{{ route('account.notifications') }}" class="pform cm-prefs">
@csrf
@foreach (['site', 'telegram'] as $field)
@if ($errors->has($field))
<x-notice type="error">{{ $errors->first($field) }}</x-notice>
@endif
@endforeach
@if (! $linked)
<p class="hint cm-unlinked">{{ __('community.settings.not_linked') }} <a class="nowrap" href="{{ route('account.telegram') }}">[&nbsp;{{ __('community.settings.link') }}&nbsp;]</a></p>
@endif
<div class="cm-matrix">
<div class="cm-matrix-head" aria-hidden="true"><span>{{ __('community.settings.kind') }}</span><span>{{ __('community.settings.site') }}</span><span>{{ __('community.settings.telegram') }}</span></div>
@foreach (NotificationTypes::ALL as $type)
<div class="cm-row" role="group" aria-labelledby="pref-{{ $type }}">
<span class="cm-row-name" id="pref-{{ $type }}">{{ __('community.settings.rows.'.$type) }}</span>
@if (in_array($type, NotificationTypes::TELEGRAM_ONLY, true))
<span class="check cm-off" aria-hidden="true"></span>
@else
<label class="check"><input type="checkbox" name="site[]" value="{{ $type }}" @checked(in_array($type, $site, true))><span class="cm-where">{{ __('community.settings.site') }}</span></label>
@endif
<label @class(['check', 'cm-off' => ! $linked])><input type="checkbox" name="telegram[]" value="{{ $type }}" @checked($linked && in_array($type, $telegram, true)) @disabled(! $linked)><span class="cm-where">{{ __('community.settings.telegram') }}</span></label>
</div>
@endforeach
</div>
<div class="acts"><x-button primary>{{ __('community.settings.save') }}</x-button></div>
</form>
</div>
@endsection
