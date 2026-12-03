@use('App\View\Format')
@use('App\View\When')
@extends('layouts.site')

@section('title', __('account.api_keys.title'))

@section('modules', 'account')

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'api_keys'])
@include('account.partials.stepup-island')
<h3>{{ __('account.api_keys.title') }}</h3>
<p>{{ __('account.api_keys.intro') }}</p>
<p class="hint">{{ __('account.api_keys.text') }}</p>
@if ($newKey !== null)
<div class="reveal" role="group" aria-labelledby="new-key-title">
<x-notice type="ok" id="new-key-title">{{ __('account.api_keys.created_notice') }}</x-notice>
<pre class="secret" id="new-api-key" dir="ltr">{{ $newKey }}</pre>
<p class="acts"><button type="button" class="linkish" data-copy="#new-api-key" hidden><span class="w-set"><span data-label="copy">[&nbsp;{{ __('account.api_keys.copy') }}&nbsp;]</span><span data-label="copied" aria-hidden="true">[&nbsp;{{ __('common.feedback.copied') }}&nbsp;]</span></span></button><span class="meta">{{ __('account.api_keys.usage') }} <code class="wrap-any" dir="ltr">Authorization: Bearer {{ $newKey }}</code></span></p>
</div>
@endif
@if ($errors->has('key'))
<x-notice type="error">{{ $errors->first('key') }}</x-notice>
@endif
@if ($keys !== [])
<ul class="acct-rows" aria-label="{{ __('account.api_keys.title') }}">
@foreach ($keys as $key)
<li class="acct-line"><span><bdi>{{ $key->name }}</bdi> <code class="meta" dir="ltr">{{ $key->prefix }}…</code> <span class="meta">· {{ Format::rich('account.api_keys.line', ['created' => When::html($key->createdAt), 'used' => $key->lastUsedAt !== null ? When::html($key->lastUsedAt) : __('account.api_keys.never')]) }}</span></span>
<form method="post" action="{{ route('account.api_keys.revoke', ['uuid' => $key->id]) }}" class="inline-act">@csrf<button type="submit" class="linkish" aria-label="{{ __('account.api_keys.revoke_label', ['name' => $key->name]) }}" data-confirm="{{ __('account.api_keys.revoke_confirm', ['name' => $key->name]) }}">[&nbsp;{{ __('account.api_keys.revoke') }}&nbsp;]</button></form></li>
@endforeach
</ul>
@else
<x-empty :text="__('account.api_keys.none')" />
@endif
<h3>{{ __('account.api_keys.new_title') }}</h3>
<form method="post" action="{{ route('account.api_keys.store') }}" class="pform" @if (($stepupOptions ?? null) !== null) data-passkey-stepup="doxland-stepup-options" @endif>
@csrf
<div class="fields">
<label for="name">{{ __('account.api_keys.name') }}</label>
<div class="ctl">
<input type="text" id="name" name="name" required maxlength="64" autocomplete="off" aria-describedby="name-hint @if ($errors->has('name')) name-error @endif" @if ($errors->has('name')) aria-invalid="true" @endif>
<x-field-error id="name-error" :messages="$errors->get('name')" />
<span class="hint" id="name-hint">{{ __('account.api_keys.name_hint') }}</span>
</div>
@if ($needsCode)
<label for="api-key-code">{{ __('account.two_factor.code') }}</label>
<div class="ctl">
<input type="text" id="api-key-code" name="code" @if (($stepupOptions ?? null) === null) required @endif maxlength="32" autocomplete="one-time-code" autocapitalize="off" spellcheck="false" dir="ltr" class="code-input" aria-describedby="api-key-code-hint @if ($errors->has('code')) api-key-code-error @endif" @if ($errors->has('code')) aria-invalid="true" @endif>
<x-field-error id="api-key-code-error" :messages="$errors->get('code')" />
<span class="hint" id="api-key-code-hint">{{ __('account.api_keys.code_hint') }}</span>
</div>
@include('account.partials.stepup')
@endif
<div class="after acts"><x-button>{{ __('account.api_keys.create') }}</x-button></div>
</div>
</form>
</div>
@endsection
