// The Skate extension for VS Code: starts `skate lsp` for `.sk8` files.
//
// The `skate` program is found through the `skate.path` setting, or else
// on `PATH`. Highlighting comes from the TextMate grammar and works
// without it.

import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { LanguageClient, LanguageClientOptions, ServerOptions } from 'vscode-languageclient/node';

let client: LanguageClient | undefined;

export async function activate(context: vscode.ExtensionContext): Promise<void> {
    context.subscriptions.push(
        vscode.workspace.onDidChangeConfiguration(async (event) => {
            if (event.affectsConfiguration('skate.path')) {
                await stopServer();
                await startServer();
            }
        }),
    );
    await startServer();
}

export async function deactivate(): Promise<void> {
    await stopServer();
}

async function startServer(): Promise<void> {
    const setting = vscode.workspace.getConfiguration('skate').get<string>('path')?.trim() || 'skate';
    const command = findProgram(setting.startsWith('~/') ? path.join(os.homedir(), setting.slice(2)) : setting);
    if (command === undefined) {
        void showNotFound(setting);
        return;
    }

    const serverOptions: ServerOptions = {
        command,
        // No `transport`: with `TransportKind.stdio` the client appends
        // `--stdio` to the arguments, which `skate lsp` doesn't take. A
        // plain command already talks over stdin and stdout.
        args: ['lsp'],
        options: { env: process.env },
    };
    const clientOptions: LanguageClientOptions = {
        documentSelector: [{ scheme: 'file', language: 'skate' }],
    };
    // The client reads the `skate.trace.server` setting itself.
    client = new LanguageClient('skate', 'Skate', serverOptions, clientOptions);
    try {
        await client.start();
    } catch (error) {
        await stopServer().catch(() => undefined);
        void vscode.window.showErrorMessage(`Couldn't start the Skate language server (${command} lsp): ${String(error)}`);
    }
}

async function stopServer(): Promise<void> {
    const running = client;
    client = undefined;
    await running?.dispose();
}

async function showNotFound(setting: string): Promise<void> {
    const where = setting === 'skate' ? '`skate` on PATH' : `\`${setting}\` (from the skate.path setting)`;
    const choice = await vscode.window.showErrorMessage(
        `Couldn't find ${where}: run \`make && sudo make install\` in the Skate repository, ` +
            'or set `skate.path` in the settings. Highlighting still works without it.',
        'Open Settings',
    );
    if (choice === 'Open Settings') {
        await vscode.commands.executeCommand('workbench.action.openSettings', 'skate.path');
    }
}

// The full path of `program` if it is an executable file: as given when it
// contains a directory, otherwise the first match on `PATH`. Checking
// first gives a clearer message than the client's spawn error.
function findProgram(program: string): string | undefined {
    const extensions =
        process.platform === 'win32' ? ['', ...(process.env.PATHEXT ?? '.EXE;.CMD;.BAT').split(';')] : [''];
    let candidates = [program];
    if (!program.includes('/') && !program.includes(path.sep)) {
        const dirs = (process.env.PATH ?? '').split(path.delimiter).filter((dir) => dir !== '');
        candidates = dirs.map((dir) => path.join(dir, program));
    }
    for (const candidate of candidates) {
        for (const extension of extensions) {
            const file = candidate + extension;
            if (isExecutable(file)) {
                return file;
            }
        }
    }
    return undefined;
}

function isExecutable(file: string): boolean {
    try {
        fs.accessSync(file, fs.constants.X_OK);
        return fs.statSync(file).isFile();
    } catch {
        return false;
    }
}
