@use('App\View\Format')
@use('App\View\Reactions')
@props(['code', 'count', 'pressed', 'url'])
<form method="post" action="{{ $url }}">@csrf<input type="hidden" name="reaction" value="{{ $code }}"><input type="hidden" name="on" value="{{ $pressed ? '0' : '1' }}"><button type="submit" class="chip" data-reaction="{{ $code }}" data-glyph="{{ Reactions::GLYPHS[$code] }}" data-name="{{ __('public.reactions.names.'.$code) }}" data-count="{{ $count }}" aria-pressed="{{ $pressed ? 'true' : 'false' }}" title="{{ Reactions::label($code, $count) }}" aria-label="{{ Reactions::label($code, $count) }}"><bdi>{{ Reactions::GLYPHS[$code] }}</bdi> <span data-n>{{ Format::number($count) }}</span></button></form>
