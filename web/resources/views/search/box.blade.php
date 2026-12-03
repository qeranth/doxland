@use('App\Core\Data\Intel\Kind')
@php
    $searchKind = isset($kind) && is_string($kind) ? $kind : null;
@endphp
<form method="post" action="{{ route('search.submit') }}" class="form search-form" role="search">
@csrf
<div class="field">
<label for="q">{{ __('public.search.label') }}</label>
<span class="inline-ctl">
<input type="search" id="q" name="q" value="{{ $query }}" minlength="2" maxlength="100" required autocomplete="off" spellcheck="false" dir="auto" placeholder="{{ __('public.search.placeholder') }}" @if ($errors->has('q')) aria-invalid="true" aria-describedby="q-error" @endif>
<x-button :primary="true">{{ __('public.search.submit') }}</x-button>
</span>
<x-field-error id="q-error" :messages="$errors->get('q')" />
</div>
<div class="field inline-ctl">
<label for="kind">{{ __('public.archive.kind_filter') }}</label>
<span class="select"><select id="kind" name="kind">
<option value="all" @selected($searchKind === null)>{{ __('public.archive.all') }}</option>
@foreach (Kind::cases() as $option)
<option value="{{ $option->value }}" @selected($searchKind === $option->value)>{{ __('public.kinds.'.$option->value) }}</option>
@endforeach
</select></span>
</div>
</form>
