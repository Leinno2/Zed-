function result = document(filename, source)
assert(isfile(filename), 'ZedMath:MissingFile', '文件已被删除。');
[folder, name, suffix] = fileparts(filename);
assert(strcmpi(folder,pwd) && strcmpi(suffix,'.m'), 'ZedMath:Directory','活动文件与 MATLAB 当前目录不一致。');
analysis = matlab.codeanalyzer.internal.analyzeCode(source);
sections = analysis.CodeSections;
info.script = strcmp(char(analysis.FileType),'ScriptFile');
info.valid = ~analysis.HasSyntaxError && ~analysis.HasStructureError;
info.starts = num2cell(sections.startLines(:));
info.ends = num2cell(sections.endLines(:));
info.resolution = '';
if isvarname(name)
    info.resolution = evalin('base', ['which(''' name ''')']);
end
info.runner = which('run');
info.runnerValid = startsWith(info.runner, [matlabroot filesep], 'IgnoreCase', true) ...
    && ~evalin('base','builtin(''exist'',''run'',''var'')');
result = jsonencode(info);
end
