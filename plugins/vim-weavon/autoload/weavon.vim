" Weavon for Vim. Each command runs the weavon program with job_start and an
" argument list, so no shell reads a file name.

let s:save_cpo = &cpo
set cpo&vim

" The Weavon input format of each Vim file type.
let s:input_formats = {
      \ 'markdown': 'markdown',
      \ 'rst': 'rst',
      \ 'org': 'org',
      \ 'tex': 'latex',
      \ 'plaintex': 'latex',
      \ 'html': 'html',
      \ }

" The file extension of each output format.
let s:output_extensions = {
      \ 'html': 'html',
      \ 'pdf': 'pdf',
      \ 'docx': 'docx',
      \ 'latex': 'tex',
      \ 'epub': 'epub',
      \ 'odt': 'odt',
      \ 'pptx': 'pptx',
      \ 'commonmark': 'md',
      \ 'gfm': 'md',
      \ 'llm-markdown': 'md',
      \ 'rst': 'rst',
      \ 'typst': 'typ',
      \ 'plain': 'txt',
      \ }

let s:diff_extensions = {
      \ 'html': 'html',
      \ 'docx': 'docx',
      \ 'pdf': 'pdf',
      \ 'criticmarkup': 'md',
      \ 'markdown': 'md',
      \ 'json': 'json',
      \ }

let s:standalone = {'html': 1, 'latex': 1}
let s:signs_ready = 0
let s:engine_warned = 0

function! s:notify(message, hl) abort
  execute 'echohl ' . (a:hl ==# '' ? 'None' : a:hl)
  echomsg 'Weavon: ' . a:message
  echohl None
endfunction

function! s:error(message) abort
  call s:notify(a:message, 'ErrorMsg')
endfunction

function! s:cmd() abort
  return get(g:, 'weavon_cmd', 'weavon')
endfunction

function! weavon#formats() abort
  return sort(keys(s:output_extensions))
endfunction

function! weavon#input_formats() abort
  return copy(s:input_formats)
endfunction

function! weavon#output_extensions() abort
  return copy(s:output_extensions)
endfunction

" Returns the full name of buffer a:buf. Vim keeps a relative name after a
" :cd, so bufname() alone can point at the wrong folder.
function! s:buf_file(buf) abort
  if bufloaded(a:buf)
    let info = getbufinfo(a:buf)
    if !empty(info)
      let name = get(info[0], 'name', '')
      if name !=# ''
        return name
      endif
    endif
  endif
  return bufname(a:buf)
endfunction

" Returns the arguments, the standard input and the folder for buffer a:buf.
function! weavon#source(buf) abort
  let file = s:buf_file(a:buf)
  let from = get(s:input_formats, getbufvar(a:buf, '&filetype'), '')
  let cwd = file !=# '' ? fnamemodify(file, ':h') : getcwd()
  if file ==# '' || getbufvar(a:buf, '&modified')
    let args = from !=# '' ? ['-f', from, '-'] : ['-']
    let text = join(getbufline(a:buf, 1, '$'), "\n") . "\n"
    return {'args': args, 'stdin': text, 'cwd': cwd, 'file': file}
  endif
  return {'args': [file], 'stdin': v:null, 'cwd': cwd, 'file': file}
endfunction

function! s:finish(state, code) abort
  if a:state.done
    return
  endif
  let a:state.done = 1
  call call(a:state.on_exit, [{
        \ 'code': a:code,
        \ 'stdout': join(a:state.stdout, ''),
        \ 'stderr': join(a:state.stderr, ''),
        \ }])
endfunction

" Runs weavon with a:args and calls a:on_exit with the result.
function! weavon#run(args, opts, on_exit) abort
  let cmd = [s:cmd()] + a:args
  let state = {'stdout': [], 'stderr': [], 'on_exit': a:on_exit, 'done': 0}
  let options = {
        \ 'cwd': a:opts.cwd,
        \ 'out_mode': 'raw',
        \ 'err_mode': 'raw',
        \ 'in_io': 'pipe',
        \ 'in_mode': 'raw',
        \ 'out_cb': {channel, message -> add(state.stdout, message)},
        \ 'err_cb': {channel, message -> add(state.stderr, message)},
        \ 'exit_cb': {job, code -> s:finish(state, code)},
        \ }
  try
    let job = job_start(cmd, options)
  catch
    call s:error(printf('Weavon could not start %s. Install weavon or set g:weavon_cmd. %s',
          \ s:cmd(), v:exception))
    return
  endtry
  if job_status(job) ==# 'fail'
    call s:error(printf('Weavon could not start %s. Install weavon or set g:weavon_cmd.', s:cmd()))
    return
  endif
  let channel = job_getchannel(job)
  if type(a:opts.stdin) == type('') && a:opts.stdin !=# ''
    call ch_sendraw(channel, a:opts.stdin)
  endif
  call ch_close_in(channel)
endfunction

function! s:failed(result) abort
  let text = trim(a:result.stderr !=# '' ? a:result.stderr : a:result.stdout)
  if text ==# ''
    let text = printf('weavon stopped with exit code %d.', a:result.code)
  endif
  call s:error(text)
endfunction

" Returns the output path next to the source file, never the source file.
function! weavon#output_path(file, ext, suffix) abort
  let suffix = type(a:suffix) == type('') ? a:suffix : ''
  let stem = a:file !=# '' ? fnamemodify(a:file, ':r') : getcwd() . '/untitled'
  let out = printf('%s%s.%s', stem, suffix, a:ext)
  if out ==# a:file
    let out = printf('%s.out.%s', stem, a:ext)
  endif
  return out
endfunction

function! s:wrote(out) abort
  call s:notify(printf('Weavon wrote %s.', fnamemodify(a:out, ':~:.')), '')
endfunction

" The JSON of weavon lint. Vim builds without json_decode read it here.
function! s:json_skip(p) abort
  let text = a:p.text
  while a:p.pos < strlen(text) && stridx(" \t\r\n", strpart(text, a:p.pos, 1)) >= 0
    let a:p.pos += 1
  endwhile
endfunction

function! s:json_string(p) abort
  let text = a:p.text
  let a:p.pos += 1
  let out = ''
  while a:p.pos < strlen(text)
    let ch = strpart(text, a:p.pos, 1)
    let a:p.pos += 1
    if ch ==# '"'
      return out
    elseif ch ==# '\'
      let esc = strpart(text, a:p.pos, 1)
      let a:p.pos += 1
      if esc ==# '"' || esc ==# '\' || esc ==# '/'
        let out .= esc
      elseif esc ==# 'b'
        let out .= "\b"
      elseif esc ==# 'f'
        let out .= "\f"
      elseif esc ==# 'n'
        let out .= "\n"
      elseif esc ==# 'r'
        let out .= "\r"
      elseif esc ==# 't'
        let out .= "\t"
      elseif esc ==# 'u'
        let code = str2nr(strpart(text, a:p.pos, 4), 16)
        let a:p.pos += 4
        if code >= 55296 && code <= 56319 && strpart(text, a:p.pos, 2) ==# '\u'
          let low = str2nr(strpart(text, a:p.pos + 2, 4), 16)
          if low >= 56320 && low <= 57343
            let code = 65536 + (code - 55296) * 1024 + (low - 56320)
            let a:p.pos += 6
          endif
        endif
        let out .= nr2char(code, 1)
      else
        throw 'weavon: bad JSON escape'
      endif
    else
      let out .= ch
    endif
  endwhile
  throw 'weavon: unterminated JSON string'
endfunction

function! s:json_sep(p, close) abort
  call s:json_skip(a:p)
  let sep = strpart(a:p.text, a:p.pos, 1)
  let a:p.pos += 1
  if sep ==# a:close
    return 1
  elseif sep ==# ','
    return 0
  endif
  throw 'weavon: bad JSON object or array'
endfunction

function! s:json_value(p) abort
  call s:json_skip(a:p)
  let text = a:p.text
  let ch = strpart(text, a:p.pos, 1)
  if ch ==# '{'
    let a:p.pos += 1
    let dict = {}
    call s:json_skip(a:p)
    if strpart(text, a:p.pos, 1) ==# '}'
      let a:p.pos += 1
      return dict
    endif
    while 1
      call s:json_skip(a:p)
      let key = s:json_string(a:p)
      call s:json_skip(a:p)
      if strpart(text, a:p.pos, 1) !=# ':'
        throw 'weavon: bad JSON object'
      endif
      let a:p.pos += 1
      let dict[key] = s:json_value(a:p)
      if s:json_sep(a:p, '}')
        return dict
      endif
    endwhile
  elseif ch ==# '['
    let a:p.pos += 1
    let list = []
    call s:json_skip(a:p)
    if strpart(text, a:p.pos, 1) ==# ']'
      let a:p.pos += 1
      return list
    endif
    while 1
      call add(list, s:json_value(a:p))
      if s:json_sep(a:p, ']')
        return list
      endif
    endwhile
  elseif ch ==# '"'
    return s:json_string(a:p)
  elseif strpart(text, a:p.pos, 4) ==# 'true'
    let a:p.pos += 4
    return v:true
  elseif strpart(text, a:p.pos, 5) ==# 'false'
    let a:p.pos += 5
    return v:false
  elseif strpart(text, a:p.pos, 4) ==# 'null'
    let a:p.pos += 4
    return v:null
  endif
  let start = a:p.pos
  while a:p.pos < strlen(text) && stridx('-+.eE0123456789', strpart(text, a:p.pos, 1)) >= 0
    let a:p.pos += 1
  endwhile
  let number = strpart(text, start, a:p.pos - start)
  if number ==# ''
    throw 'weavon: bad JSON value'
  endif
  return number =~# '[.eE]' ? str2float(number) : str2nr(number)
endfunction

function! s:json_decode(text) abort
  if exists('*json_decode')
    return json_decode(a:text)
  endif
  let parser = {'text': a:text, 'pos': 0}
  let value = s:json_value(parser)
  call s:json_skip(parser)
  if parser.pos < strlen(parser.text)
    throw 'weavon: trailing text in JSON'
  endif
  return value
endfunction

let s:quickfix_types = {'error': 'E', 'warning': 'W', 'info': 'I', 'note': 'I', 'help': 'N'}

" Turns the JSON findings of weavon lint into quickfix items.
function! weavon#to_quickfix(findings) abort
  let items = []
  for finding in a:findings
    let loc = get(finding, 'location', {})
    if type(loc) != type({})
      let loc = {}
    endif
    let start_line = get(loc, 'start_line', 1)
    let start_col = get(loc, 'start_col', 1)
    let lnum = start_line > 0 ? start_line : 1
    let col = start_col > 0 ? start_col : 1
    let end_lnum = get(loc, 'end_line', start_line)
    let end_col = get(loc, 'end_col', start_col)
    if end_lnum < lnum
      let end_lnum = lnum
    endif
    if end_col < col
      let end_col = col
    endif
    let message = get(finding, 'message', '')
    let help = get(finding, 'help', v:null)
    if type(help) == type('') && help !=# ''
      let message .= "\n" . help
    endif
    call add(items, {
          \ 'lnum': lnum,
          \ 'col': col,
          \ 'end_lnum': end_lnum,
          \ 'end_col': end_col,
          \ 'type': get(s:quickfix_types, get(finding, 'severity', ''), 'W'),
          \ 'text': message,
          \ 'module': 'weavon',
          \ })
  endfor
  return items
endfunction

function! s:define_signs() abort
  if s:signs_ready || !exists('*sign_define')
    return
  endif
  call sign_define('weavonError', {'text': 'E>', 'texthl': 'ErrorMsg'})
  call sign_define('weavonWarning', {'text': 'W>', 'texthl': 'WarningMsg'})
  call sign_define('weavonInfo', {'text': 'I>', 'texthl': 'Question'})
  call sign_define('weavonNote', {'text': 'N>', 'texthl': 'Title'})
  let s:signs_ready = 1
endfunction

function! s:show_signs(buf, items) abort
  if !exists('*sign_place') || !bufloaded(a:buf)
    return
  endif
  call s:define_signs()
  if exists('*sign_unplace')
    call sign_unplace('weavon', {'buffer': a:buf})
  endif
  let names = {'E': 'weavonError', 'W': 'weavonWarning', 'I': 'weavonInfo', 'N': 'weavonNote'}
  for item in a:items
    call sign_place(0, 'weavon', get(names, item.type, 'weavonWarning'), a:buf, {'lnum': item.lnum})
  endfor
endfunction

function! s:on_lint(buf, open, result) abort
  if a:result.code != 0
    return s:failed(a:result)
  endif
  let text = a:result.stdout !=# '' ? a:result.stdout : '[]'
  try
    let findings = s:json_decode(text)
  catch
    return s:error('weavon lint printed text that is not JSON.')
  endtry
  if type(findings) != type([]) || !bufexists(a:buf)
    return
  endif
  let items = weavon#to_quickfix(findings)
  for item in items
    let item.bufnr = a:buf
  endfor
  call s:show_signs(a:buf, items)
  if a:open
    if empty(items)
      call s:notify('Weavon found no problems.', '')
    else
      call setqflist([], ' ', {'title': 'weavon lint', 'items': items})
      copen
    endif
  endif
endfunction

" Checks buffer a:buf and shows the findings. a:open also opens the quickfix
" list.
function! weavon#lint(buf, open) abort
  let buf = a:buf <= 0 ? bufnr('%') : a:buf
  let src = weavon#source(buf)
  let args = ['lint', '--diagnostics=json', '--fail-on', 'never']
  if src.file ==# ''
    call add(args, '--no-check-files')
  endif
  call extend(args, src.args)
  call weavon#run(args, src, function('s:on_lint', [buf, a:open]))
endfunction

function! s:on_fmt(buf, text, tick, result) abort
  if a:result.code != 0
    return s:failed(a:result)
  endif
  if a:result.stdout ==# a:text || !bufloaded(a:buf)
    return
  endif
  if getbufvar(a:buf, 'changedtick') != a:tick
    call s:notify('The buffer changed while weavon fmt ran. Run :WeavonFmt again.', 'WarningMsg')
    return
  endif
  let formatted = split(substitute(a:result.stdout, "\n*$", '', ''), "\n", 1)
  if empty(formatted)
    let formatted = ['']
  endif
  let old_count = len(getbufline(a:buf, 1, '$'))
  let view = winbufnr(0) == a:buf ? winsaveview() : {}
  call setbufline(a:buf, 1, formatted)
  if old_count > len(formatted)
    call deletebufline(a:buf, len(formatted) + 1, '$')
  endif
  if !empty(view)
    call winrestview(view)
  endif
endfunction

" Formats the Markdown buffer a:buf with weavon fmt.
function! weavon#fmt(buf) abort
  let buf = a:buf <= 0 ? bufnr('%') : a:buf
  let text = join(getbufline(buf, 1, '$'), "\n") . "\n"
  let file = s:buf_file(buf)
  let cwd = file !=# '' ? fnamemodify(file, ':h') : getcwd()
  let tick = getbufvar(buf, 'changedtick')
  call weavon#run(['fmt', '-'], {'stdin': text, 'cwd': cwd},
        \ function('s:on_fmt', [buf, text, tick]))
endfunction

function! s:on_convert(out, result) abort
  if a:result.code != 0
    return s:failed(a:result)
  endif
  call s:wrote(a:out)
endfunction

" Returns g:weavon_pdf_args without --pdf-engine. The plugin keeps the
" embedded engine for :WeavonPdf.
function! s:pdf_args() abort
  let out = []
  let args = get(g:, 'weavon_pdf_args', [])
  let index = 0
  while index < len(args)
    let arg = args[index]
    if arg ==# '--pdf-engine'
      let index += 2
      continue
    elseif arg =~# '^--pdf-engine='
      let index += 1
      continue
    endif
    call add(out, arg)
    let index += 1
  endwhile
  if len(out) != len(args) && !s:engine_warned
    let s:engine_warned = 1
    call s:notify('g:weavon_pdf_args cannot change --pdf-engine. The plugin uses the embedded engine.', 'WarningMsg')
  endif
  return out
endfunction

" Converts the current buffer to a:to. a:output is optional.
function! weavon#convert(to, output) abort
  let ext = get(s:output_extensions, a:to, '')
  if ext ==# ''
    return s:error(printf('%s is not an output format of :WeavonConvert.', a:to))
  endif
  let src = weavon#source(bufnr('%'))
  let out = a:output !=# '' ? a:output : weavon#output_path(src.file, ext, '')
  let args = copy(src.args)
  call extend(args, ['-t', a:to, '-o', out])
  if has_key(s:standalone, a:to)
    call add(args, '-s')
  endif
  if a:to ==# 'pdf'
    call add(args, '--pdf-engine=embedded')
    call extend(args, s:pdf_args())
  endif
  call weavon#run(args, src, function('s:on_convert', [out]))
endfunction

function! s:on_diff(out, result) abort
  if a:result.code != 0
    return s:failed(a:result)
  endif
  call s:wrote(a:out)
endfunction

" Writes a redline that compares a:other (the older file) with the current
" buffer.
function! weavon#diff(other, to, output) abort
  let to = a:to ==# '' ? 'html' : a:to
  let ext = get(s:diff_extensions, to, '')
  if ext ==# ''
    return s:error(printf('%s is not an output format of :WeavonDiff.', to))
  endif
  let src = weavon#source(bufnr('%'))
  let out = a:output !=# '' ? a:output : weavon#output_path(src.file, ext, '.diff')
  " -f would set the format of both files, so the new text uses --from-new.
  let new_args = src.args[0] ==# '-f' ? ['--from-new', src.args[1], '-'] : src.args
  let args = ['diff', fnamemodify(a:other, ':p')] + new_args
  call extend(args, ['-t', to, '-o', out])
  if to ==# 'html'
    call add(args, '-s')
  endif
  call weavon#run(args, src, function('s:on_diff', [out]))
endfunction

function! s:command_convert(...) abort
  if a:0 >= 1 && a:1 !=# ''
    return weavon#convert(a:1, a:0 >= 2 ? a:2 : '')
  endif
  let formats = weavon#formats()
  let menu = ['Weavon output format:']
  let index = 1
  for name in formats
    call add(menu, printf('%2d. %s', index, name))
    let index += 1
  endfor
  let choice = inputlist(menu)
  if choice >= 1 && choice <= len(formats)
    call weavon#convert(formats[choice - 1], '')
  endif
endfunction

function! s:command_pdf(...) abort
  call weavon#convert('pdf', a:0 >= 1 ? a:1 : '')
endfunction

function! s:command_lint() abort
  call weavon#lint(0, 1)
endfunction

function! s:command_fmt() abort
  call weavon#fmt(0)
endfunction

function! s:command_diff(...) abort
  if a:0 >= 1
    call weavon#diff(a:1, a:0 >= 2 ? a:2 : '', a:0 >= 3 ? a:3 : '')
  endif
endfunction

function! weavon#complete_convert(arglead, cmdline, cursorpos) abort
  let words = split(strpart(a:cmdline, 0, a:cursorpos), '\s\+')
  let limit = a:arglead ==# '' ? 1 : 2
  if len(words) > limit
    return getcompletion(a:arglead, 'file')
  endif
  return filter(weavon#formats(), 'stridx(v:val, a:arglead) == 0')
endfunction

" Makes the user commands. Calling it again replaces them.
function! weavon#create_commands() abort
  command! -nargs=* -complete=customlist,weavon#complete_convert
        \ WeavonConvert call s:command_convert(<f-args>)
  command! -nargs=? -complete=file WeavonPdf call s:command_pdf(<f-args>)
  command! -nargs=0 WeavonLint call s:command_lint()
  command! -nargs=0 WeavonFmt call s:command_fmt()
  command! -nargs=+ -complete=file WeavonDiff call s:command_diff(<f-args>)
endfunction

function! weavon#create_autocmd() abort
  augroup weavon
    autocmd!
    if get(g:, 'weavon_lint_on_save', 1)
      autocmd BufWritePost *
            \ if has_key(weavon#input_formats(),
            \ getbufvar(str2nr(expand('<abuf>')), '&filetype'))
            \ | call weavon#lint(str2nr(expand('<abuf>')), 0)
            \ | endif
    endif
  augroup END
endfunction

" Sets the options and makes the commands and the save hook.
function! weavon#setup(opts) abort
  if has_key(a:opts, 'cmd')
    let g:weavon_cmd = a:opts.cmd
  endif
  if has_key(a:opts, 'lint_on_save')
    let g:weavon_lint_on_save = a:opts.lint_on_save
  endif
  if has_key(a:opts, 'pdf_args')
    let g:weavon_pdf_args = a:opts.pdf_args
  endif
  call weavon#create_commands()
  call weavon#create_autocmd()
endfunction

let &cpo = s:save_cpo
unlet s:save_cpo
