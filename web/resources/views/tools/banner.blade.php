@use('App\View\Banner')
@extends('layouts.site')

@section('title', __('public.tools.banner.title'))

@section('content')
<div class="banner-tool" data-banner-tool>
<h2>{{ __('public.tools.banner.title') }}</h2>
<div class="field">
<label for="banner-words">{{ __('public.tools.banner.words') }}</label>
<input type="text" id="banner-words" value="doxland" maxlength="24" autocomplete="off" spellcheck="false" dir="ltr" data-banner-words>
</div>
<fieldset class="radios inline">
<legend>{{ __('public.tools.banner.font') }}</legend>
@foreach (['block', 'slab', 'small', 'thin'] as $font)
<label class="check"><input type="radio" name="banner_font" value="{{ $font }}" @checked($font === 'small')>{{ __('public.tools.banner.fonts.'.$font) }}</label>
@endforeach
</fieldset>
<pre class="banner-out" id="banner-out" dir="ltr" tabindex="0" role="region" aria-label="{{ __('public.tools.banner.preview') }}" data-scroll-box data-cue="{{ __('common.scroll.cue') }}" data-banner-preview>{{ Banner::small() }}</pre>
<p class="status" data-banner-status role="status" aria-live="polite"></p>
<noscript><p class="notice notice-info">[*] {{ __('public.tools.banner.nojs') }} <a href="{{ route('paste.new') }}">[&nbsp;{{ __('common.nav.new') }}&nbsp;]</a></p></noscript>
<div class="actions">
<button type="button" class="linkish" data-banner-copy hidden>[&nbsp;{{ __('public.tools.banner.copy') }}&nbsp;]</button>
<x-button type="button" :primary="true" data-banner-use hidden>{{ __('public.tools.banner.use') }}</x-button>
</div>
</div>
@endsection
